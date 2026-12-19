//! Live BlueZ state over the system bus: adapter power/discovery
//! plus device properties, watched via `org.bluez` signals with a
//! snapshot re-read on wake (and a 500 ms process timeout as the
//! safety net). State *changes* (power/pair/connect/...) stay with
//! the `bluetooth-*` exec ops in `interaction::bluetooth` — this
//! module only observes, plus owns discovery start/stop, mirroring
//! the old QML `Quickshell.Bluetooth` exception.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use dbus::arg::{RefArg, Variant, cast};
use dbus::blocking::Connection;
use dbus::channel::MatchingReceiver;
use dbus::message::{MatchRule, MessageType};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BtDevice {
    pub address: String,
    pub name: String,
    pub icon: String,
    pub connected: bool,
    pub paired: bool,
    pub bonded: bool,
    pub trusted: bool,
    pub battery_pct: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluezSnapshot {
    pub available: bool,
    pub powered: bool,
    pub discovering: bool,
    pub devices: Vec<BtDevice>,
}

/// Commands the UI thread can send to the monitor thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BluezCommand {
    SetDiscovering(bool),
}

/// Handle for discovery control (desired-state, reconciled by the
/// monitor thread whenever the adapter is known).
pub struct BluezHandle {
    tx: Sender<BluezCommand>,
}

impl BluezHandle {
    pub fn set_discovering(&self, on: bool) {
        let _ = self.tx.send(BluezCommand::SetDiscovering(on));
    }
}

/// Spawn the monitor thread. Snapshots are sent only when they
/// change; the receiver gets an initial snapshot promptly.
pub fn spawn_monitor(tx: Sender<BluezSnapshot>) -> BluezHandle {
    let (cmd_tx, cmd_rx) = channel();
    std::thread::spawn(move || monitor_loop(tx, cmd_rx));
    BluezHandle { tx: cmd_tx }
}

type PropsMap = HashMap<String, Variant<Box<dyn RefArg>>>;

fn monitor_loop(out: Sender<BluezSnapshot>, cmds: Receiver<BluezCommand>) {
    let signalled = Arc::new(AtomicBool::new(true));
    let mut conn: Option<Connection> = None;
    let mut last: Option<BluezSnapshot> = None;
    let mut desired_discovering: Option<bool> = None;

    loop {
        // Drain commands into desired state (works while offline).
        while let Ok(cmd) = cmds.try_recv() {
            desired_discovering = Some(matches!(cmd, BluezCommand::SetDiscovering(true)));
        }

        if conn.is_none() {
            match Connection::new_system() {
                Ok(c) => {
                    let mut rule = MatchRule::new();
                    rule.msg_type = Some(MessageType::Signal);
                    rule.sender = Some("org.bluez".into());
                    let _ = c.add_match_no_cb(&rule.match_str());
                    let flag = signalled.clone();
                    c.start_receive(
                        rule,
                        Box::new(move |_msg, _conn| {
                            flag.store(true, Ordering::Relaxed);
                            true
                        }),
                    );
                    conn = Some(c);
                    last = None;
                }
                Err(_) => {
                    let snap = BluezSnapshot::default();
                    if last.as_ref() != Some(&snap) {
                        let _ = out.send(snap.clone());
                        last = Some(snap);
                    }
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let conn_ref = conn.as_ref().expect("connected above");

        match read_snapshot(conn_ref) {
            Ok((snap, adapter_path)) => {
                if let Some(want) = desired_discovering
                    && snap.discovering != want
                {
                    set_discovering(conn_ref, &adapter_path, want);
                }
                if last.as_ref() != Some(&snap) {
                    let _ = out.send(snap.clone());
                    last = Some(snap);
                }
            }
            Err(_) => {
                conn = None;
                let snap = BluezSnapshot::default();
                if last.as_ref() != Some(&snap) {
                    let _ = out.send(snap.clone());
                    last = Some(snap);
                }
                continue;
            }
        }

        signalled.store(false, Ordering::Relaxed);
        let _ = conn_ref.process(Duration::from_millis(500));
    }
}

fn set_discovering(conn: &Connection, adapter_path: &str, on: bool) {
    let proxy = conn.with_proxy("org.bluez", adapter_path, Duration::from_secs(2));
    let member = if on {
        "StartDiscovery"
    } else {
        "StopDiscovery"
    };
    let _: Result<(), dbus::Error> = proxy.method_call("org.bluez.Adapter1", member, ());
}

fn read_snapshot(conn: &Connection) -> Result<(BluezSnapshot, String), dbus::Error> {
    let proxy = conn.with_proxy("org.bluez", "/", Duration::from_secs(2));
    // Outer keys are object paths ('o'), not strings — HashMap<String, _>
    // silently parses to an empty map against a{oa{sa{sv}}}.
    let (objects,): (HashMap<dbus::Path, HashMap<String, PropsMap>>,) = proxy.method_call(
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        (),
    )?;
    let mut adapter: Option<(String, bool, bool)> = None;
    let mut devices: Vec<BtDevice> = Vec::new();
    let mut paths: Vec<(String, &HashMap<String, PropsMap>)> = objects
        .iter()
        .map(|(path, ifaces)| (path.to_string(), ifaces))
        .collect();
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, ifaces) in &paths {
        if let Some(props) = ifaces.get("org.bluez.Adapter1")
            && adapter.is_none()
        {
            adapter = Some((
                path.clone(),
                get_bool(props, "Powered"),
                get_bool(props, "Discovering"),
            ));
        }
        if let Some(props) = ifaces.get("org.bluez.Device1") {
            let battery = get_pct(props, "BatteryPercentage").or_else(|| {
                ifaces
                    .get("org.bluez.Battery1")
                    .and_then(|battery_props| get_pct(battery_props, "Percentage"))
            });
            devices.push(BtDevice {
                address: get_str(props, "Address").unwrap_or_else(|| path.clone()),
                name: get_str(props, "Name")
                    .or_else(|| get_str(props, "Alias"))
                    .unwrap_or_default(),
                icon: get_str(props, "Icon").unwrap_or_default(),
                connected: get_bool(props, "Connected"),
                paired: get_bool(props, "Paired"),
                bonded: get_bool(props, "Bonded"),
                trusted: get_bool(props, "Trusted"),
                battery_pct: battery,
            });
        }
    }
    devices.sort_by(|a, b| a.address.cmp(&b.address));
    let (adapter_path, powered, discovering) = adapter.unwrap_or_default();
    Ok((
        BluezSnapshot {
            available: !adapter_path.is_empty(),
            powered,
            discovering,
            devices,
        },
        adapter_path,
    ))
}

fn get_bool(props: &PropsMap, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| cast::<bool>(v.0.as_ref()))
        .copied()
        .unwrap_or(false)
}

fn get_str(props: &PropsMap, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|v| cast::<String>(v.0.as_ref()))
        .cloned()
}

fn get_pct(props: &PropsMap, key: &str) -> Option<i32> {
    let v = props.get(key)?;
    if let Some(n) = cast::<u8>(v.0.as_ref()) {
        return Some(*n as i32);
    }
    if let Some(n) = cast::<i32>(v.0.as_ref()) {
        return Some(*n);
    }
    if let Some(n) = cast::<u16>(v.0.as_ref()) {
        return Some(*n as i32);
    }
    cast::<u32>(v.0.as_ref()).map(|n| *n as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_equality_detects_changes() {
        let mut a = BluezSnapshot {
            available: true,
            powered: true,
            discovering: false,
            devices: vec![BtDevice {
                address: "AA:BB".into(),
                connected: true,
                ..BtDevice::default()
            }],
        };
        let b = a.clone();
        assert_eq!(a, b);
        a.devices[0].connected = false;
        assert_ne!(a, b);
    }

    /// Live-bus smoke test (ignored in CI): spawns the monitor and
    /// expects an initial snapshot within a couple of seconds.
    #[test]
    #[ignore = "needs a live system bus with org.bluez"]
    fn live_snapshot_arrives() {
        let (tx, rx) = channel();
        let _handle = spawn_monitor(tx);
        let snap = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("initial snapshot");
        eprintln!(
            "bluez snapshot: available={} powered={} discovering={} devices={:?}",
            snap.available,
            snap.powered,
            snap.discovering,
            snap.devices
                .iter()
                .map(|d| (d.address.clone(), d.name.clone(), d.connected))
                .collect::<Vec<_>>()
        );
    }
}
