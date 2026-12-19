//! Hyprland IPC client: command socket queries/dispatches plus the
//! `.socket2.sock` event stream. This replaces the QML shell's
//! `Quickshell.Hyprland` bridge (monitors, workspaces, focused
//! monitor, workspace activation, raw events like `fullscreen`).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct WorkspaceRef {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MonitorInfo {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "activeWorkspace")]
    pub active_workspace: Option<WorkspaceRef>,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default, rename = "mirrorOf")]
    pub mirror_of: Option<String>,
    /// Compositor-space position (for SNI Activate coordinates).
    #[serde(default)]
    pub x: i64,
    #[serde(default)]
    pub y: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct WorkspaceInfo {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "monitorID")]
    pub monitor_id: i64,
    #[serde(default)]
    pub windows: i64,
    /// Currently visible on some monitor (Hyprland `active` flag).
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ClientInfo {
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub workspace: Option<WorkspaceRef>,
    #[serde(default)]
    pub monitor: i64,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    /// Hyprland fullscreen state: 0 none, 1 maximized, 2+ real fullscreen.
    #[serde(default)]
    pub fullscreen: i64,
}

/// One `.socket2.sock` event line (`name>>data`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyprEvent {
    pub name: String,
    pub data: String,
}

fn runtime_hypr_dir() -> Result<PathBuf, String> {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        let base = PathBuf::from(dir).join("hypr");
        if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE")
            && !sig.is_empty()
        {
            return Ok(base.join(sig));
        }
        // Fall back to the newest instance dir present.
        if let Ok(entries) = std::fs::read_dir(&base) {
            let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && let Ok(meta) = entry.metadata()
                    && let Ok(modified) = meta.modified()
                    && best.as_ref().is_none_or(|(at, _)| modified > *at)
                {
                    best = Some((modified, path));
                }
            }
            if let Some((_, path)) = best {
                return Ok(path);
            }
        }
        return Err("hyprland: HYPRLAND_INSTANCE_SIGNATURE is unset".to_string());
    }
    Err("hyprland: XDG_RUNTIME_DIR is unset".to_string())
}

pub fn command_socket() -> Result<PathBuf, String> {
    Ok(runtime_hypr_dir()?.join(".socket.sock"))
}

pub fn event_socket() -> Result<PathBuf, String> {
    Ok(runtime_hypr_dir()?.join(".socket2.sock"))
}

fn send_command(command: &str) -> Result<String, String> {
    let path = command_socket()?;
    let mut stream = UnixStream::connect(&path)
        .map_err(|e| format!("hyprland: connect {}: {}", path.display(), e))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(command.as_bytes())
        .map_err(|e| format!("hyprland: write: {e}"))?;
    let mut reply = String::new();
    BufReader::new(stream)
        .read_to_string(&mut reply)
        .map_err(|e| format!("hyprland: read: {e}"))?;
    Ok(reply.trim().to_string())
}

/// Issue a `j/<command>` JSON query.
pub fn query_json(command: &str) -> Result<Value, String> {
    let reply = send_command(&format!("j/{command}"))?;
    serde_json::from_str(&reply).map_err(|e| format!("hyprland: decode {command} reply: {e}"))
}

/// Issue a Lua dispatch request, e.g. `hl.dsp.focus({workspace = "2"})`
/// (Hyprland 0.3.x interpolates raw Lua on the dispatch endpoint).
pub fn dispatch(request: &str) -> Result<(), String> {
    let reply = send_command(&format!("dispatch {request}"))?;
    if reply == "ok" || reply.starts_with("ok") {
        Ok(())
    } else {
        Err(format!("hyprland: dispatch {request}: {reply}"))
    }
}

/// Focus workspace `id` (existing or empty slot alike).
pub fn focus_workspace(id: i64) -> Result<(), String> {
    dispatch(&format!("hl.dsp.focus({{workspace = \"{id}\"}})"))
}

fn parse_monitors(reply: &str) -> Result<Vec<MonitorInfo>, String> {
    serde_json::from_str(reply).map_err(|e| format!("hyprland: decode monitors: {e}"))
}

fn parse_workspaces(reply: &str) -> Result<Vec<WorkspaceInfo>, String> {
    serde_json::from_str(reply).map_err(|e| format!("hyprland: decode workspaces: {e}"))
}

fn parse_clients(reply: &str) -> Result<Vec<ClientInfo>, String> {
    serde_json::from_str(reply).map_err(|e| format!("hyprland: decode clients: {e}"))
}

pub fn monitors() -> Result<Vec<MonitorInfo>, String> {
    parse_monitors(&send_command("j/monitors")?)
}

pub fn workspaces() -> Result<Vec<WorkspaceInfo>, String> {
    parse_workspaces(&send_command("j/workspaces")?)
}

pub fn clients() -> Result<Vec<ClientInfo>, String> {
    parse_clients(&send_command("j/clients")?)
}

/// The monitor Hyprland reports as focused, if any.
pub fn focused_monitor() -> Result<Option<MonitorInfo>, String> {
    Ok(monitors()?.into_iter().find(|m| m.focused))
}

/// True when `monitor`'s active workspace shows a real-fullscreen
/// client (`fullscreen > 1`; maximized windows report 1 and keep the
/// bar). This is the old Bar.qml migration rule.
pub fn has_real_fullscreen(monitor: &MonitorInfo, clients: &[ClientInfo]) -> bool {
    let Some(active) = &monitor.active_workspace else {
        return false;
    };
    clients.iter().any(|c| {
        c.monitor == monitor.id
            && c.workspace.as_ref().is_some_and(|w| w.id == active.id)
            && c.fullscreen > 1
    })
}

/// Subscribe to the event stream on a background thread. The thread
/// exits when the receiver is dropped; it reconnects with a short
/// backoff if the socket drops mid-session (Hyprland restart).
pub fn subscribe_events() -> Result<Receiver<HyprEvent>, String> {
    let (tx, rx) = channel();
    let path = event_socket()?;
    std::thread::spawn(move || {
        loop {
            let stream = match UnixStream::connect(&path) {
                Ok(stream) => stream,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
            };
            let reader = BufReader::new(stream);
            let mut alive = true;
            for line in reader.lines() {
                let Ok(line) = line else {
                    alive = false;
                    break;
                };
                let Some((name, data)) = line.split_once(">>") else {
                    continue;
                };
                let event = HyprEvent {
                    name: name.to_string(),
                    data: data.to_string(),
                };
                if tx.send(event).is_err() {
                    return; // receiver dropped: shell is gone
                }
            }
            let _ = alive;
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_monitors_json() {
        let reply = r#"[{"id":0,"name":"DP-2","focused":false,"disabled":false,"mirrorOf":"none",
            "activeWorkspace":{"id":1,"name":"1"}},
            {"id":1,"name":"DP-1","focused":true,"disabled":false,"mirrorOf":"none",
            "activeWorkspace":{"id":2,"name":"2"}}]"#;
        let monitors = parse_monitors(reply).unwrap();
        assert_eq!(monitors.len(), 2);
        assert_eq!(monitors[0].name, "DP-2");
        assert_eq!(monitors[0].active_workspace.as_ref().unwrap().id, 1);
        assert!(monitors[1].focused);
    }

    #[test]
    fn parses_clients_and_fullscreen_rule() {
        let reply = r#"[{"address":"0x1","monitor":0,"class":"firefox","title":"t",
            "fullscreen":2,"workspace":{"id":1,"name":"1"}},
            {"address":"0x2","monitor":0,"class":"term","title":"u",
            "fullscreen":1,"workspace":{"id":1,"name":"1"}}]"#;
        let clients = parse_clients(reply).unwrap();
        let monitor = MonitorInfo {
            id: 0,
            name: "DP-2".into(),
            active_workspace: Some(WorkspaceRef {
                id: 1,
                name: "1".into(),
            }),
            ..MonitorInfo::default()
        };
        assert!(has_real_fullscreen(&monitor, &clients));
        let maximized_only = vec![clients[1].clone()];
        assert!(!has_real_fullscreen(&monitor, &maximized_only));
    }

    #[test]
    fn parses_workspaces_json() {
        let reply = r#"[{"id":1,"name":"1","monitorID":0,"windows":3},
            {"id":2,"name":"2","monitorID":1,"windows":0}]"#;
        let workspaces = parse_workspaces(reply).unwrap();
        assert_eq!(workspaces[0].monitor_id, 0);
        assert_eq!(workspaces[1].windows, 0);
    }

    #[test]
    fn event_line_splits_on_first_separator() {
        let line = "focusedmon>>DP-2,1";
        let (name, data) = line.split_once(">>").unwrap();
        assert_eq!(name, "focusedmon");
        assert_eq!(data, "DP-2,1");
    }
}
