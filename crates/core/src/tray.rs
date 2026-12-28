//! StatusNotifier tray host (+watcher when nobody else owns it).
//!
//! Two modes, decided per connection by who owns
//! `org.kde.StatusNotifierWatcher`:
//! * **Foreign watcher** (e.g. another shell still running):
//!   register as a host, consume its item list + signals.
//! * **Own watcher** (the usual case once this is the only shell):
//!   own the name, serve `RegisterStatusNotifierItem/Host`, keep
//!   the registry, emit the registered/unregistered signals, and
//!   present ourselves as the (single) registered host.
//!
//! Item properties are re-read on any relevant signal; snapshots
//! are sent to the UI only when they change. Menus are fetched by
//! recursive `GetLayout` walks on `com.canonical.dbusmenu`.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dbus::arg::{RefArg, Variant, cast};
use dbus::blocking::Connection;
use dbus::blocking::stdintf::org_freedesktop_dbus::RequestNameReply;
use dbus::channel::{MatchingReceiver, Sender as _};
use dbus::message::{MatchRule, MessageType};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
/// Default object path for items registered by bare bus name (and
/// the suffix registrations are qualified with).
const ITEM_PATH: &str = "/StatusNotifierItem";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrayItem {
    pub bus_name: String,
    pub path: String,
    pub id: String,
    pub title: String,
    /// "Passive" | "Active" | "NeedsAttention"
    pub status: String,
    pub icon_name: String,
    /// Largest icon pixmap as (width, height, RGBA-ish bytes as sent).
    pub icon_pixmap: Option<(i32, i32, Vec<u8>)>,
    /// Attention icon (shown when status is NeedsAttention, e.g.
    /// Discord's mention badge).
    pub attention_pixmap: Option<(i32, i32, Vec<u8>)>,
    pub attention_name: String,
    pub tooltip: String,
    pub menu_path: Option<String>,
    pub only_menu: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraySnapshot {
    pub items: Vec<TrayItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: i32,
    pub label: String,
    pub icon_name: String,
    pub enabled: bool,
    pub separator: bool,
    pub checked: bool,
    /// True when this item has a submenu (children fetched lazily
    /// on entry: full-tree fetches are what made menus take 1-2s).
    pub has_children: bool,
    pub children: Vec<MenuEntry>,
}

#[derive(Debug)]
pub enum TrayCommand {
    Activate {
        bus: String,
        path: String,
        x: i32,
        y: i32,
    },
    SecondaryActivate {
        bus: String,
        path: String,
        x: i32,
        y: i32,
    },
    FetchMenu {
        bus: String,
        menu_path: String,
        reply: Sender<Result<Vec<MenuEntry>, String>>,
    },
    FetchChildren {
        bus: String,
        menu_path: String,
        parent_id: i32,
        reply: Sender<Result<Vec<MenuEntry>, String>>,
    },
    MenuEvent {
        bus: String,
        path: String,
        id: i32,
    },
    AboutToShow {
        bus: String,
        path: String,
        id: i32,
    },
}

pub struct TrayHandle {
    tx: Sender<TrayCommand>,
}

impl TrayHandle {
    pub fn activate(&self, bus: &str, path: &str, x: i32, y: i32) {
        let _ = self.tx.send(TrayCommand::Activate {
            bus: bus.to_string(),
            path: path.to_string(),
            x,
            y,
        });
    }

    pub fn secondary_activate(&self, bus: &str, path: &str, x: i32, y: i32) {
        let _ = self.tx.send(TrayCommand::SecondaryActivate {
            bus: bus.to_string(),
            path: path.to_string(),
            x,
            y,
        });
    }

    pub fn fetch_menu(
        &self,
        bus: &str,
        menu_path: &str,
        reply: Sender<Result<Vec<MenuEntry>, String>>,
    ) {
        let _ = self.tx.send(TrayCommand::FetchMenu {
            bus: bus.to_string(),
            menu_path: menu_path.to_string(),
            reply,
        });
    }

    pub fn fetch_children(
        &self,
        bus: &str,
        menu_path: &str,
        parent_id: i32,
        reply: Sender<Result<Vec<MenuEntry>, String>>,
    ) {
        let _ = self.tx.send(TrayCommand::FetchChildren {
            bus: bus.to_string(),
            menu_path: menu_path.to_string(),
            parent_id,
            reply,
        });
    }

    pub fn menu_event(&self, bus: &str, path: &str, id: i32) {
        let _ = self.tx.send(TrayCommand::MenuEvent {
            bus: bus.to_string(),
            path: path.to_string(),
            id,
        });
    }

    pub fn about_to_show(&self, bus: &str, path: &str, id: i32) {
        let _ = self.tx.send(TrayCommand::AboutToShow {
            bus: bus.to_string(),
            path: path.to_string(),
            id,
        });
    }
}

pub fn spawn(tx: Sender<TraySnapshot>) -> TrayHandle {
    let (cmd_tx, cmd_rx) = channel();
    std::thread::spawn(move || monitor_loop(tx, cmd_rx));
    TrayHandle { tx: cmd_tx }
}

#[derive(Default)]
struct Registry {
    items: Vec<String>,
    host_registered: bool,
}

fn monitor_loop(out: Sender<TraySnapshot>, cmds: Receiver<TrayCommand>) {
    loop {
        let conn = match Connection::new_session() {
            Ok(conn) => conn,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let own_watcher = matches!(
            conn.request_name(WATCHER_NAME, false, true, true),
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)
        );
        let registry = Arc::new(Mutex::new(Registry {
            host_registered: own_watcher,
            ..Registry::default()
        }));
        let dirty = Arc::new(std::sync::atomic::AtomicBool::new(true));
        install_matches(&conn, own_watcher, &registry, &dirty);
        let mut host_registered = own_watcher;
        let mut last: Option<TraySnapshot> = None;
        let mut watcher_retry_at = std::time::Instant::now() + Duration::from_secs(2);

        loop {
            // If a foreign watcher owns the name now but frees it
            // (old shell exiting), take over on the next reconnect
            // cycle by re-requesting periodically.
            if !own_watcher && std::time::Instant::now() >= watcher_retry_at {
                watcher_retry_at = std::time::Instant::now() + Duration::from_secs(2);
                if matches!(
                    conn.request_name(WATCHER_NAME, false, true, true),
                    Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)
                ) {
                    break; // reconnect cleanly as the watcher owner
                }
            }
            while let Ok(cmd) = cmds.try_recv() {
                execute_command(&conn, cmd);
            }
            if !own_watcher && !host_registered {
                let unique = conn.unique_name().to_string();
                let proxy = conn.with_proxy(WATCHER_NAME, WATCHER_PATH, Duration::from_secs(2));
                let register_result: Result<(), dbus::Error> =
                    proxy.method_call(WATCHER_IFACE, "RegisterStatusNotifierHost", (unique,));
                if register_result.is_ok() {
                    host_registered = true;
                }
            }
            if dirty.swap(false, std::sync::atomic::Ordering::Relaxed) || last.is_none() {
                let services = if own_watcher {
                    registry.lock().unwrap().items.clone()
                } else {
                    read_watcher_items(&conn)
                };
                let snap = TraySnapshot {
                    items: services
                        .iter()
                        .filter_map(|s| read_item(&conn, s))
                        .collect(),
                };
                if last.as_ref() != Some(&snap) {
                    let _ = out.send(snap.clone());
                    last = Some(snap);
                }
            }
            match conn.process(Duration::from_millis(100)) {
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
}

mod watcher;
use watcher::*;
/// A registrable item service must split into a valid bus name and
/// object path; `with_proxy` panics on anything else.
fn valid_service(service: &str) -> bool {
    let (bus, path) = split_service(service);
    valid_bus_path(&bus, &path)
}

fn valid_bus_path(bus: &str, path: &str) -> bool {
    dbus::strings::BusName::new(bus).is_ok() && dbus::strings::Path::new(path).is_ok()
}

/// Normalise a registration argument to `bus/path` (mirrors
/// Quickshell's `qualifiedItem`): a leading `/` means "my object
/// path" and takes the sender's bus name; a bare bus name gets the
/// default item path.
fn qualify_service(service: &str, sender: Option<&str>) -> String {
    if let Some(rest) = service.strip_prefix('/') {
        match sender {
            Some(sender) => format!("{sender}/{rest}"),
            None => service.to_string(),
        }
    } else if service.is_empty() || service.contains('/') {
        service.to_string()
    } else {
        format!("{service}{ITEM_PATH}")
    }
}

fn split_service(service: &str) -> (String, String) {
    match service.find('/') {
        Some(index) => (
            service[..index].to_string(),
            format!("/{}", &service[index + 1..]),
        ),
        None => (service.to_string(), ITEM_PATH.to_string()),
    }
}

fn read_watcher_items(conn: &Connection) -> Vec<String> {
    let proxy = conn.with_proxy(WATCHER_NAME, WATCHER_PATH, Duration::from_secs(2));
    let result: Result<(PropsMap,), dbus::Error> =
        proxy.method_call(PROPS_IFACE, "GetAll", (WATCHER_IFACE,));
    match result {
        Ok((props,)) => props
            .get("RegisteredStatusNotifierItems")
            .and_then(|v| cast::<Vec<String>>(v.0.as_ref()))
            .cloned()
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

mod item;
use item::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_splitting() {
        assert_eq!(
            split_service(":1.42/StatusNotifierItem"),
            (":1.42".to_string(), "/StatusNotifierItem".to_string())
        );
        assert_eq!(
            split_service("org.kde.Foo/StatusNotifierItem"),
            ("org.kde.Foo".to_string(), "/StatusNotifierItem".to_string())
        );
        assert_eq!(
            split_service("org.kde.Foo"),
            ("org.kde.Foo".to_string(), ITEM_PATH.to_string())
        );
        assert_eq!(
            qualify_service("org.kde.Foo", None),
            "org.kde.Foo/StatusNotifierItem"
        );
        assert_eq!(
            qualify_service("/StatusNotifierItem", Some(":1.9")),
            ":1.9/StatusNotifierItem"
        );
        assert_eq!(qualify_service("", Some(":1.9")), "");
    }
}

#[cfg(test)]
mod live_tests {
    #[test]
    #[ignore = "needs a session bus with a StatusNotifier watcher"]
    fn live_snapshot_from_watcher() {
        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = super::spawn(tx);
        let snap = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("tray snapshot");
        eprintln!(
            "{:?}",
            snap.items
                .iter()
                .map(|i| (i.id.clone(), i.status.clone()))
                .collect::<Vec<_>>()
        );
        assert!(!snap.items.is_empty(), "expected at least one tray item");
    }
}

#[cfg(test)]
mod live_menu_tests {
    #[test]
    #[ignore = "needs a session bus with tray items + menus"]
    fn live_fetch_menu() {
        let conn = dbus::blocking::Connection::new_session().expect("session bus");
        let services = super::read_watcher_items(&conn);
        eprintln!("services: {services:?}");
        assert!(!services.is_empty());
        let mut saw_entries = false;
        for service in &services {
            let Some(item) = super::read_item(&conn, service) else {
                continue;
            };
            eprintln!(
                "item {} title={:?} icon_name={:?} menu={:?} pixmap={:?}",
                item.id,
                item.title,
                item.icon_name,
                item.menu_path,
                item.icon_pixmap.as_ref().map(|(w, h, d)| (*w, *h, d.len()))
            );
            if let Some(menu_path) = &item.menu_path {
                match super::fetch_menu(&conn, &item.bus_name, menu_path) {
                    Ok(entries) => {
                        eprintln!(
                            "menu entries: {:?}",
                            entries.iter().map(|e| e.label.clone()).collect::<Vec<_>>()
                        );
                        if !entries.is_empty() {
                            saw_entries = true;
                        }
                    }
                    Err(error) => eprintln!("fetch_menu failed: {error}"),
                }
            }
        }
        assert!(saw_entries, "expected at least one menu with entries");
    }
}

/// Advance one argument and cast it (Iter::get does not advance).
fn take_arg<T: Clone + 'static>(iter: &mut dbus::arg::Iter<'_>) -> Option<T> {
    Iterator::next(iter).and_then(|boxed| cast::<T>(boxed.as_ref()).cloned())
}
