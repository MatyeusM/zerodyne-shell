//! IPC client side: talks to the running shell's control socket
//! (ping/stop/control ops). Spawns the shell detached when needed
//! (control actions such as `-A`).

use serde_json::Value;
use std::time::Duration;

use zerodyne_core::ipc::{Request, Response, ping, send};

fn sock() -> std::path::PathBuf {
    zerodyne_core::paths::sock_file()
}

pub fn alive() -> bool {
    ping(&sock())
}

fn query(request: Request) -> Result<Response, String> {
    send(&sock(), &request).map_err(|e| e.to_string())
}

/// Send a control op (`toggle-launcher`, `lock`, ...) to the shell.
/// Returns the response `message`, if any.
pub fn control(op: &str) -> Result<String, String> {
    let response = query(Request {
        op: op.to_string(),
        target: None,
        args: vec![],
    })?;
    if !response.ok {
        return Err(response.error);
    }
    Ok(response
        .data
        .as_ref()
        .and_then(|d| d.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

/// Stop the running shell.
pub fn quit() -> Result<(), String> {
    if !alive() {
        return Err("shell is not running".to_string());
    }
    let _ = query(Request {
        op: "stop".to_string(),
        target: None,
        args: vec![],
    });
    // Wait briefly for the process to exit and clean up.
    for _ in 0..30 {
        if !alive() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("shell did not stop".to_string())
}

/// Spawn the shell detached (own session, stdio to /dev/null) and
/// wait for its socket to answer.
fn spawn_shell(verbose: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let mut command = std::process::Command::new(exe);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().map_err(|e| format!("spawn shell: {e}"))?;
    if verbose {
        eprintln!("zerodyne: spawned shell pid {}", child.id());
    }
    for _ in 0..50 {
        if alive() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("shell did not answer within 5s".to_string())
}

/// Ensure a shell is running, then send it a control op derived from
/// the CLI action name.
pub fn ensure_shell_and_control(action: &str, verbose: bool) -> Result<String, String> {
    let op = match action {
        "app-launcher" => "toggle-launcher",
        "lock" => "lock",
        "power-menu" => "toggle-power",
        "wallpaper" => "wallpaper-update",
        other => return Err(format!("unknown control action {other}")),
    };
    if !alive() {
        spawn_shell(verbose)?;
    }
    control(op)
}
