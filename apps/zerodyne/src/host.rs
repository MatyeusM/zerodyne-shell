//! Shell process host: owns the long-lived loop. Starts the IPC
//! server thread (control socket at the core's `paths::sock_file`),
//! then runs the Wayland backend on the main thread. Core monitors/
//! interactions are shared between the IPC thread and UI workers.
//!
//! IPC ops: `ping`, `stop` plus shell controls `toggle-launcher`,
//! `toggle-power`, `lock`, `unlock`, `lock-status`,
//! `wallpaper-update` — dispatched to the backend loop over a
//! channel; oneshot replies carry the QML-parity strings
//! (`ok` / `already-locked` / `locked` / `unlocked`).

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use serde_json::json;
use zerodyne_core::Core;
use zerodyne_core::ipc::{Request, Response, read_request, write_response};

use crate::client;

pub enum ControlCommand {
    Quit,
    ToggleLauncher,
    TogglePower,
    Lock(Sender<String>),
    Unlock,
    LockStatus(Sender<String>),
    WallpaperUpdate,
}

pub fn run(force: bool, verbose: bool) -> i32 {
    if client::alive() {
        if force {
            if verbose {
                eprintln!("zerodyne: stopping existing shell (--force)");
            }
            if let Err(error) = client::quit() {
                eprintln!("zerodyne: {error}");
                return 1;
            }
        } else {
            eprintln!("zerodyne: shell is already running (use -f to restart, -Q to stop)");
            return 1;
        }
    }

    let core = Arc::new(Core::new());
    core.start_background();
    let (control_tx, control_rx) = channel::<ControlCommand>();
    let server = IpcServer::spawn(core.clone(), control_tx);
    let code = crate::backend::run_shell(core.clone(), control_rx, verbose);
    core.stop_background();
    server.stop();
    code
}

struct IpcServer {
    stop: Arc<AtomicBool>,
    sock_path: PathBuf,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl IpcServer {
    fn spawn(core: Arc<Core>, control_tx: Sender<ControlCommand>) -> Self {
        let sock_path = zerodyne_core::paths::sock_file();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_sock = sock_path.clone();
        let handle = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("zerodyne-ipc".to_string())
                .stack_size(128 * 1024)
                .spawn(move || serve(core, control_tx, thread_sock, stop))
                .ok()
        };
        Self {
            stop,
            sock_path,
            handle,
        }
    }

    fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Nudge the accept loop with a dummy connection.
        if self.sock_path.exists() {
            let _ = std::os::unix::net::UnixStream::connect(&self.sock_path);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.sock_path);
        let _ = std::fs::remove_file(zerodyne_core::paths::pid_file());
    }
}

fn serve(
    core: Arc<Core>,
    control_tx: Sender<ControlCommand>,
    sock_path: PathBuf,
    stop: Arc<AtomicBool>,
) {
    if let Some(parent) = sock_path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        eprintln!("zerodyne: ipc dir {}: {error}", parent.display());
        return;
    }
    let _ = std::fs::remove_file(&sock_path);
    let listener = match UnixListener::bind(&sock_path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("zerodyne: ipc listen {}: {error}", sock_path.display());
            return;
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(error) = listener.set_nonblocking(true) {
        eprintln!("zerodyne: ipc nonblocking: {error}");
    }
    // Pidfile, for tooling parity with the old daemon (best effort;
    // the socket is the real liveness signal).
    let pid_path = zerodyne_core::paths::pid_file();
    let _ = std::fs::write(&pid_path, format!("{}\n", std::process::id()));

    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let core = core.clone();
                let control_tx = control_tx.clone();
                let _ = std::thread::Builder::new()
                    .name("zerodyne-ipc-client".to_string())
                    .stack_size(128 * 1024)
                    .spawn(move || handle_conn(core, control_tx, stream));
            }
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                eprintln!("zerodyne: ipc accept: {error}");
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

fn handle_conn(
    core: Arc<Core>,
    control_tx: Sender<ControlCommand>,
    mut stream: std::os::unix::net::UnixStream,
) {
    let response = match read_request(&mut stream) {
        Ok(request) => dispatch(&core, &control_tx, &request),
        Err(error) => Response::error(error.to_string()),
    };
    let _ = write_response(&mut stream, &response);
}

fn dispatch(_core: &Core, control_tx: &Sender<ControlCommand>, req: &Request) -> Response {
    match req.op.as_str() {
        "ping" => Response::ok(json!({"pong": true})),
        "stop" => {
            let _ = control_tx.send(ControlCommand::Quit);
            Response::ok(json!({"stopping": true}))
        }
        "toggle-launcher" => {
            eprintln!(
                "zerodyne: timing ipc recv t={}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            let _ = control_tx.send(ControlCommand::ToggleLauncher);
            Response::ok(json!({"message": "ok"}))
        }
        "toggle-power" => {
            let _ = control_tx.send(ControlCommand::TogglePower);
            Response::ok(json!({"message": "ok"}))
        }
        "wallpaper-update" => {
            let _ = control_tx.send(ControlCommand::WallpaperUpdate);
            Response::ok(json!({"message": "ok"}))
        }
        "lock" => control_string(control_tx, ControlCommand::Lock),
        "lock-status" => control_string(control_tx, ControlCommand::LockStatus),
        "unlock" => {
            let _ = control_tx.send(ControlCommand::Unlock);
            Response::ok(json!({"message": "ok"}))
        }
        other => Response::error(format!("unknown op {other:?} (want ping|stop|controls)")),
    }
}

fn control_string<F>(control_tx: &Sender<ControlCommand>, make: F) -> Response
where
    F: FnOnce(Sender<String>) -> ControlCommand,
{
    let (reply_tx, reply_rx) = channel();
    if control_tx.send(make(reply_tx)).is_err() {
        return Response::error("shell loop unreachable");
    }
    match reply_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(message) => Response::ok(json!({"message": message})),
        Err(_) => Response::error("shell loop did not reply"),
    }
}
