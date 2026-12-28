//! `org.freedesktop.Notifications` server (session bus), mirroring
//! the QML shell's capability flags: body + body-markup + actions,
//! no persistence, no inline replies, no image support.
//!
//! The server owns the bus name when it can get it (retrying while
//! another shell holds it, so install-order does not matter), maps
//! `Notify` calls to [`NotificationEvent`]s for the UI store, and
//! emits `NotificationClosed` / `ActionInvoked` signals on command
//! from the app (`NotificationHandle`).

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dbus::arg::{RefArg, Variant, cast};
use dbus::blocking::Connection;
use dbus::blocking::stdintf::org_freedesktop_dbus::RequestNameReply;
use dbus::channel::MatchingReceiver;
use dbus::channel::Sender as _;
use dbus::message::{MatchRule, MessageType};

const BUS_NAME: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationData {
    pub id: u32,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    /// 0 = low, 1 = normal, 2 = critical.
    pub urgency: u8,
    /// Sender-requested expiry in ms (-1 = server default).
    pub expire_timeout_ms: i32,
    pub actions: Vec<(String, String)>,
}

impl NotificationData {
    pub fn has_default_action(&self) -> bool {
        self.actions.iter().any(|(key, _)| key == "default")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationEvent {
    Notify(NotificationData),
    /// The sending app called CloseNotification (or the id replaced).
    Closed(u32),
}

#[derive(Debug)]
enum NotificationCommand {
    InvokeAction(u32, String),
    Close(u32, i32),
}

#[derive(Default)]
struct NotificationIds {
    last: u32,
    active: std::collections::HashSet<u32>,
}

impl NotificationIds {
    fn allocate(&mut self, replaces: u32) -> u32 {
        if self.active.contains(&replaces) {
            return replaces;
        }
        loop {
            self.last = self.last.wrapping_add(1).max(1);
            if self.active.insert(self.last) {
                return self.last;
            }
        }
    }
}

type Registry = Arc<Mutex<NotificationIds>>;

/// App-side handle: asks the server thread to emit signals.
pub struct NotificationHandle {
    ids: Registry,
    tx: Sender<NotificationCommand>,
}

impl NotificationHandle {
    pub fn invoke_action(&self, id: u32, key: &str) {
        let _ = self
            .tx
            .send(NotificationCommand::InvokeAction(id, key.to_string()));
    }

    /// `reason`: 1 expired, 2 dismissed by user, 3 closed by call,
    /// 4 undefined (freedesktop spec values).
    pub fn close(&self, id: u32, reason: i32) {
        if self.ids.lock().unwrap().active.remove(&id) {
            let _ = self.tx.send(NotificationCommand::Close(id, reason));
        }
    }
}

pub fn spawn_server(tx: Sender<NotificationEvent>) -> NotificationHandle {
    let (cmd_tx, cmd_rx) = channel();
    let ids = Registry::default();
    let server_ids = ids.clone();
    std::thread::spawn(move || server_loop(tx, cmd_rx, server_ids));
    NotificationHandle { tx: cmd_tx, ids }
}

fn server_loop(
    events: Sender<NotificationEvent>,
    cmds: Receiver<NotificationCommand>,
    ids: Registry,
) {
    loop {
        let conn = match Connection::new_session() {
            Ok(conn) => conn,
            Err(_) => {
                drain_commands(&cmds, None);
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        if !acquire_name(&conn, &cmds) {
            continue;
        }
        install_dispatcher(&conn, events.clone(), ids.clone());
        // Serve until the connection breaks.
        loop {
            drain_commands(&cmds, Some(&conn));
            match conn.process(Duration::from_millis(500)) {
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
}

fn drain_commands(cmds: &Receiver<NotificationCommand>, conn: Option<&Connection>) {
    while let Ok(cmd) = cmds.try_recv() {
        let Some(conn) = conn else { return };
        match cmd {
            NotificationCommand::InvokeAction(id, key) => {
                let msg = dbus::Message::signal(
                    &OBJECT_PATH.into(),
                    &INTERFACE.into(),
                    &"ActionInvoked".into(),
                )
                .append2(id, key);
                let _ = conn.send(msg);
            }
            NotificationCommand::Close(id, reason) => {
                let msg = dbus::Message::signal(
                    &OBJECT_PATH.into(),
                    &INTERFACE.into(),
                    &"NotificationClosed".into(),
                )
                .append2(id, reason as u32);
                let _ = conn.send(msg);
            }
        }
    }
}

/// Request the bus name, retrying (and still draining app commands
/// into the void) while another owner holds it.
fn acquire_name(conn: &Connection, cmds: &Receiver<NotificationCommand>) -> bool {
    loop {
        match conn.request_name(BUS_NAME, false, true, true) {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {
                return true;
            }
            Ok(_) | Err(_) => {
                drain_commands(cmds, None);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn install_dispatcher(conn: &Connection, events: Sender<NotificationEvent>, ids: Registry) {
    let mut rule = MatchRule::new();
    rule.msg_type = Some(MessageType::MethodCall);
    rule.path = Some(OBJECT_PATH.into());
    rule.interface = Some(INTERFACE.into());
    let _ = conn.add_match_no_cb(&rule.match_str());
    conn.start_receive(
        rule,
        Box::new(move |msg: dbus::Message, conn: &Connection| {
            handle_call(&msg, conn, &events, &ids);
            true
        }),
    );
}

fn handle_call(
    msg: &dbus::Message,
    conn: &Connection,
    events: &Sender<NotificationEvent>,
    ids: &Registry,
) {
    let member = msg.member().map(|m| m.to_string());
    match member.as_deref() {
        Some("Notify") => match parse_notify(msg, ids) {
            Some(data) => {
                let id = data.id;
                let _ = events.send(NotificationEvent::Notify(data));
                let _ = conn.send(msg.method_return().append1(id));
            }
            None => {
                eprintln!("zerodyne: notifications: malformed Notify call, replying with error");
                let _ = conn.send(error_reply(msg, "org.freedesktop.DBus.Error.InvalidArgs"));
            }
        },
        Some("GetCapabilities") => {
            let caps: Vec<String> = ["actions", "body", "body-markup"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let _ = conn.send(msg.method_return().append1(caps));
        }
        Some("CloseNotification") => {
            let mut iter = dbus::arg::Iter::new(msg);
            if let Some(id) = iter.get::<u32>()
                && ids.lock().unwrap().active.remove(&id)
            {
                let _ = events.send(NotificationEvent::Closed(id));
                let signal = dbus::Message::signal(
                    &OBJECT_PATH.into(),
                    &INTERFACE.into(),
                    &"NotificationClosed".into(),
                )
                .append2(id, 3u32);
                let _ = conn.send(signal);
            }
            let _ = conn.send(msg.method_return());
        }
        Some("GetServerInformation") => {
            let reply = msg
                .method_return()
                .append1("zerodyne")
                .append1("zerodyne")
                .append1("1.0.0")
                .append1("1.2");
            let _ = conn.send(reply);
        }
        _ => {
            let description = std::ffi::CString::new("unknown method").unwrap_or_default();
            let reply = msg.error(
                &"org.freedesktop.Notifications.UnknownMethod".into(),
                &description,
            );
            let _ = conn.send(reply);
        }
    }
}

fn error_reply(msg: &dbus::Message, name: &str) -> dbus::Message {
    let description = std::ffi::CString::new("notification server error").unwrap_or_default();
    msg.error(&name.into(), &description)
}

fn parse_notify(msg: &dbus::Message, ids: &Registry) -> Option<NotificationData> {
    // Generic refarg parsing + casts: typed Iter::get on this reply
    // shape proved unreliable for the u32 slot (libnotify sends the
    // textbook (susssas{sv}i) signature, verified by probing).
    let arg_sigs: Vec<String> = {
        let mut probe = dbus::arg::Iter::new(msg);
        probe
            .by_ref()
            .map(|arg| format!("{:?}", arg.signature()))
            .collect()
    };
    let mut iter = dbus::arg::Iter::new(msg);
    macro_rules! arg {
        ($ty:ty, $name:expr) => {
            match Iterator::next(&mut iter).and_then(|boxed| cast::<$ty>(boxed.as_ref()).cloned()) {
                Some(value) => value,
                None => {
                    eprintln!(
                        "zerodyne: notifications: Notify arg {} failed to parse (arg types {:?})",
                        $name, arg_sigs
                    );
                    return None;
                }
            }
        };
    }
    let app_name: String = arg!(String, "app_name");
    let replaces_id: u32 = arg!(u32, "replaces_id");
    let _app_icon: String = arg!(String, "app_icon");
    let summary: String = arg!(String, "summary");
    let body: String = arg!(String, "body");
    let flat_actions: Vec<String> = arg!(Vec<String>, "actions");
    // Hints stay borrowed (Variant values are not Clone): parsed
    // into a local box that outlives the urgency extraction below.
    let hints_box = match Iterator::next(&mut iter) {
        Some(boxed) => boxed,
        None => {
            eprintln!(
                "zerodyne: notifications: Notify arg hints failed to parse (arg types {:?})",
                arg_sigs
            );
            return None;
        }
    };
    let hints: &HashMap<String, Variant<Box<dyn RefArg>>> =
        match cast::<HashMap<String, Variant<Box<dyn RefArg>>>>(hints_box.as_ref()) {
            Some(hints) => hints,
            None => {
                eprintln!(
                    "zerodyne: notifications: Notify arg hints failed to parse (arg types {:?})",
                    arg_sigs
                );
                return None;
            }
        };
    let expire_timeout_ms: i32 = arg!(i32, "expire_timeout");

    let mut actions: Vec<(String, String)> = Vec::new();
    let mut pairs = flat_actions.iter();
    while let (Some(key), Some(label)) = (pairs.next(), pairs.next()) {
        actions.push((key.clone(), label.clone()));
    }

    let urgency = hints
        .get("urgency")
        .and_then(|v| {
            cast::<u8>(v.0.as_ref())
                .copied()
                .or_else(|| cast::<i32>(v.0.as_ref()).map(|n| *n as u8))
        })
        .unwrap_or(1)
        .min(2);

    let id = ids.lock().unwrap().allocate(replaces_id);

    Some(NotificationData {
        id,
        app_name,
        summary,
        body,
        urgency,
        expire_timeout_ms,
        actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_requires_a_live_id_and_wrap_skips_active_ids() {
        let mut ids = NotificationIds::default();
        assert_eq!(ids.allocate(2), 1);
        assert_eq!(ids.allocate(1), 1);
        assert_eq!(ids.allocate(0), 2);
        ids.last = u32::MAX;
        assert_eq!(ids.allocate(0), 3);
        ids.active.remove(&1);
        assert_eq!(ids.allocate(1), 4);
    }

    #[test]
    fn default_action_detection() {
        let data = NotificationData {
            actions: vec![
                ("open".into(), "Open".into()),
                ("default".into(), "Default".into()),
            ],
            ..NotificationData::default()
        };
        assert!(data.has_default_action());
        let plain = NotificationData::default();
        assert!(!plain.has_default_action());
    }
}

#[cfg(test)]
mod live_tests {
    /// Full round-trip on a private bus: spawn dbus-daemon, run the
    /// server against it, send a Notify from a client connection,
    /// assert the reply id and the forwarded event payload.
    #[test]
    #[ignore = "spawns a private dbus-daemon; run explicitly"]
    fn live_notify_roundtrip_on_private_bus() {
        use std::time::Duration;
        let out = std::process::Command::new("dbus-daemon")
            .args(["--session", "--fork", "--print-address=1", "--print-pid=1"])
            .output()
            .expect("dbus-daemon");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut lines = stdout.lines();
        let address = lines.next().expect("bus address").trim().to_string();
        let pid: i32 = lines
            .next()
            .expect("daemon pid")
            .trim()
            .parse()
            .expect("pid");

        // SAFETY: this ignored test is run explicitly, single-purpose.
        unsafe {
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = super::spawn_server(tx);

        let client = dbus::blocking::Connection::new_session().expect("client connection");
        let proxy = client.with_proxy(
            super::BUS_NAME,
            super::OBJECT_PATH,
            Duration::from_millis(500),
        );
        // Wait for the server to own the name.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let info: Result<(String, String, String, String), dbus::Error> =
                proxy.method_call(super::INTERFACE, "GetServerInformation", ());
            if info.is_ok() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "server never owned the name"
            );
            std::thread::sleep(Duration::from_millis(200));
        }

        let hints: std::collections::HashMap<
            String,
            dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>,
        > = std::collections::HashMap::new();
        let reply: Result<(u32,), dbus::Error> = proxy.method_call(
            super::INTERFACE,
            "Notify",
            (
                "probe-app".to_string(),
                0u32,
                "".to_string(),
                "Probe Summary".to_string(),
                "Probe <b>body</b>".to_string(),
                vec!["default".to_string(), "Open".to_string()],
                hints,
                -1i32,
            ),
        );
        let (id,) = reply.expect("Notify reply");
        assert!(id >= 1, "id={id}");

        let event = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("forwarded event");
        match event {
            super::NotificationEvent::Notify(data) => {
                assert_eq!(data.summary, "Probe Summary");
                assert_eq!(data.body, "Probe <b>body</b>");
                assert_eq!(data.id, id);
                assert!(data.has_default_action());
            }
            other => panic!("unexpected event {other:?}"),
        }

        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .status();
    }
}
