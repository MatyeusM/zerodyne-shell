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

fn install_matches(
    conn: &Connection,
    own_watcher: bool,
    registry: &Arc<Mutex<Registry>>,
    dirty: &Arc<std::sync::atomic::AtomicBool>,
) {
    // PropertiesChanged (items + watcher): re-read everything.
    {
        let mut rule = MatchRule::new();
        rule.msg_type = Some(MessageType::Signal);
        rule.interface = Some(PROPS_IFACE.into());
        rule.member = Some("PropertiesChanged".into());
        let _ = conn.add_match_no_cb(&rule.match_str());
        let flag = dirty.clone();
        conn.start_receive(
            rule,
            Box::new(move |_msg, _conn| {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
                true
            }),
        );
    }
    if own_watcher {
        // Our own watcher object: method calls from tray apps.
        install_watcher_dispatcher(conn, registry.clone(), dirty.clone());
        // Item deaths: prune the registry.
        let mut rule = MatchRule::new();
        rule.msg_type = Some(MessageType::Signal);
        rule.sender = Some("org.freedesktop.DBus".into());
        rule.interface = Some("org.freedesktop.DBus".into());
        rule.member = Some("NameOwnerChanged".into());
        let _ = conn.add_match_no_cb(&rule.match_str());
        let reg = registry.clone();
        let flag = dirty.clone();
        conn.start_receive(
            rule,
            Box::new(move |msg: dbus::Message, conn: &Connection| {
                let mut iter = dbus::arg::Iter::new(&msg);
                let name: Option<String> = take_arg(&mut iter);
                let _old: Option<String> = take_arg(&mut iter);
                let new_owner: Option<String> = take_arg(&mut iter);
                if let (Some(name), Some(new_owner)) = (name, new_owner)
                    && new_owner.is_empty()
                {
                    let mut removed: Vec<String> = Vec::new();
                    {
                        let mut guard = reg.lock().unwrap();
                        let before = guard.items.len();
                        guard.items.retain(|service| {
                            let (bus, _) = split_service(service);
                            if bus == name {
                                removed.push(service.clone());
                                false
                            } else {
                                true
                            }
                        });
                        if guard.items.len() != before {
                            flag.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    for service in removed {
                        emit_signal(conn, "StatusNotifierUnregistered", &service);
                    }
                }
                true
            }),
        );
    } else {
        // Foreign watcher: registration signals.
        let mut rule = MatchRule::new();
        rule.msg_type = Some(MessageType::Signal);
        rule.sender = Some(WATCHER_NAME.into());
        rule.interface = Some(WATCHER_IFACE.into());
        let _ = conn.add_match_no_cb(&rule.match_str());
        let flag = dirty.clone();
        conn.start_receive(
            rule,
            Box::new(move |_msg, _conn| {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
                true
            }),
        );
    }
}

fn install_watcher_dispatcher(
    conn: &Connection,
    registry: Arc<Mutex<Registry>>,
    dirty: Arc<std::sync::atomic::AtomicBool>,
) {
    let mut rule = MatchRule::new();
    rule.msg_type = Some(MessageType::MethodCall);
    rule.path = Some(WATCHER_PATH.into());
    let _ = conn.add_match_no_cb(&rule.match_str());
    conn.start_receive(
        rule,
        Box::new(move |msg: dbus::Message, conn: &Connection| {
            handle_watcher_call(&msg, conn, &registry, &dirty);
            true
        }),
    );
}

fn handle_watcher_call(
    msg: &dbus::Message,
    conn: &Connection,
    registry: &Arc<Mutex<Registry>>,
    dirty: &Arc<std::sync::atomic::AtomicBool>,
) {
    let iface = msg.interface().map(|i| i.to_string());
    let member_owned = msg.member();
    let member = member_owned.as_ref().map(|m| m.to_string());
    let mut iter = dbus::arg::Iter::new(msg);
    match (iface.as_deref(), member.as_deref()) {
        (Some(WATCHER_IFACE), Some("RegisterStatusNotifierItem")) => {
            // Some apps register an empty/invalid service when the
            // watcher appears; storing it would panic later in
            // `with_proxy` (its From impls unwrap), which under
            // `panic = "abort"` kills the whole shell. Accept the
            // call, ignore the item.
            let sender = msg.sender().map(|name| name.to_string());
            if let Some(raw) = iter.get::<String>() {
                let service = qualify_service(&raw, sender.as_deref());
                if valid_service(&service) {
                    let mut guard = registry.lock().unwrap();
                    if !guard.items.contains(&service) {
                        guard.items.push(service.clone());
                        drop(guard);
                        emit_signal(conn, "StatusNotifierItemRegistered", &service);
                        emit_items_changed(conn, registry);
                        dirty.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }
            let _ = conn.send(msg.method_return());
        }
        (Some(WATCHER_IFACE), Some("RegisterStatusNotifierHost")) => {
            registry.lock().unwrap().host_registered = true;
            let _ = conn.send(msg.method_return());
        }
        (Some(PROPS_IFACE), Some("Get")) => {
            let interface: Option<String> = take_arg(&mut iter);
            let prop: Option<String> = take_arg(&mut iter);
            let reply = watcher_property(registry, interface.as_deref(), prop.as_deref())
                .map(|value| msg.method_return().append1(value));
            match reply {
                Some(reply) => {
                    let _ = conn.send(reply);
                }
                None => {
                    let _ = conn.send(error_reply(msg, "org.freedesktop.DBus.Error.InvalidArgs"));
                }
            }
        }
        (Some(PROPS_IFACE), Some("GetAll")) => {
            let interface: Option<String> = iter.get();
            let mut props: HashMap<String, Variant<Box<dyn RefArg>>> = HashMap::new();
            let guard = registry.lock().unwrap();
            if interface
                .as_deref()
                .is_none_or(|i| i == WATCHER_IFACE || i.is_empty())
            {
                props.insert(
                    "RegisteredStatusNotifierItems".to_string(),
                    Variant(Box::new(guard.items.clone()) as Box<dyn RefArg>),
                );
                props.insert(
                    "IsStatusNotifierHostRegistered".to_string(),
                    Variant(Box::new(guard.host_registered) as Box<dyn RefArg>),
                );
                props.insert(
                    "ProtocolVersion".to_string(),
                    Variant(Box::new(1i32) as Box<dyn RefArg>),
                );
            }
            drop(guard);
            let _ = conn.send(msg.method_return().append1(props));
        }
        (Some(PROPS_IFACE), Some("Set")) => {
            let _ = conn.send(error_reply(
                msg,
                "org.freedesktop.DBus.Error.PropertyReadOnly",
            ));
        }
        _ => {
            let _ = conn.send(error_reply(msg, "org.freedesktop.DBus.Error.UnknownMethod"));
        }
    }
}

fn watcher_property(
    registry: &Arc<Mutex<Registry>>,
    interface: Option<&str>,
    prop: Option<&str>,
) -> Option<Variant<Box<dyn RefArg>>> {
    let iface_ok = interface.is_none_or(|i| i == WATCHER_IFACE || i.is_empty());
    if !iface_ok {
        return None;
    }
    let guard = registry.lock().unwrap();
    match prop {
        Some("RegisteredStatusNotifierItems") => {
            Some(Variant(Box::new(guard.items.clone()) as Box<dyn RefArg>))
        }
        Some("IsStatusNotifierHostRegistered") => {
            Some(Variant(Box::new(guard.host_registered) as Box<dyn RefArg>))
        }
        Some("ProtocolVersion") => Some(Variant(Box::new(1i32) as Box<dyn RefArg>)),
        _ => None,
    }
}

fn emit_items_changed(conn: &Connection, registry: &Arc<Mutex<Registry>>) {
    let items = registry.lock().unwrap().items.clone();
    let mut changed: HashMap<String, Variant<Box<dyn RefArg>>> = HashMap::new();
    changed.insert(
        "RegisteredStatusNotifierItems".to_string(),
        Variant(Box::new(items) as Box<dyn RefArg>),
    );
    let msg = dbus::Message::signal(
        &WATCHER_PATH.into(),
        &PROPS_IFACE.into(),
        &"PropertiesChanged".into(),
    )
    .append1(WATCHER_IFACE.to_string())
    .append1(changed)
    .append1(Vec::<String>::new());
    let _ = conn.send(msg);
}

fn emit_signal(conn: &Connection, member: &str, service: &str) {
    let msg = dbus::Message::signal(&WATCHER_PATH.into(), &WATCHER_IFACE.into(), &member.into())
        .append1(service.to_string());
    let _ = conn.send(msg);
}

fn error_reply(msg: &dbus::Message, name: &str) -> dbus::Message {
    let description = std::ffi::CString::new("tray watcher error").unwrap_or_default();
    msg.error(&name.into(), &description)
}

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

type PropsMap = HashMap<String, Variant<Box<dyn RefArg>>>;

/// One SNI icon pixmap set entry: (width, height, ARGB bytes).
type PixmapSet = Vec<(i32, i32, Vec<u8>)>;
/// dbusmenu GetLayout reply: (revision, (id, properties, children)).
type LayoutReply = (u32, (i32, PropsMap, Vec<Variant<Box<dyn RefArg>>>));

fn read_item(conn: &Connection, service: &str) -> Option<TrayItem> {
    if !valid_service(service) {
        return None;
    }
    let (bus, path) = split_service(service);
    let proxy = conn.with_proxy(&bus, &path, Duration::from_secs(2));
    let (props,): (PropsMap,) = proxy
        .method_call(PROPS_IFACE, "GetAll", (ITEM_IFACE,))
        .ok()?;
    let status = get_str(&props, "Status").unwrap_or_default();
    let tooltip = get_tooltip(&props);
    let icon_pixmap = get_pixmap(conn, &bus, &path, "IconPixmap");
    let attention_pixmap = get_pixmap(conn, &bus, &path, "AttentionIconPixmap");
    Some(TrayItem {
        bus_name: bus,
        path,
        id: get_str(&props, "Id").unwrap_or_default(),
        title: get_str(&props, "Title").unwrap_or_default(),
        status,
        icon_name: get_str(&props, "IconName").unwrap_or_default(),
        icon_pixmap,
        attention_pixmap,
        attention_name: get_str(&props, "AttentionIconName").unwrap_or_default(),
        tooltip,
        menu_path: props
            .get("Menu")
            .and_then(|v| cast::<dbus::Path>(v.0.as_ref()))
            .map(|p| p.to_string())
            .filter(|p| p.len() > 1),
        only_menu: get_bool(&props, "ItemIsMenu"),
    })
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

fn get_pixmap(
    conn: &Connection,
    bus: &str,
    path: &str,
    property: &str,
) -> Option<(i32, i32, Vec<u8>)> {
    // Wire-typed parse (generic Variant trees do not downcast to
    // concrete tuples): Properties.Get -> Variant<Vec<(w,h,data)>>.
    let proxy = conn.with_proxy(bus, path, Duration::from_secs(2));
    let (variant,): (Variant<PixmapSet>,) = proxy
        .method_call(PROPS_IFACE, "Get", (ITEM_IFACE, property))
        .ok()?;
    variant.0.into_iter().max_by_key(|(w, h, _)| (*w).max(*h))
}

fn get_tooltip(props: &PropsMap) -> String {
    let Some(v) = props.get("ToolTip") else {
        return String::new();
    };
    let Some(parts) = cast::<VecDeque<Box<dyn RefArg>>>(v.0.as_ref()) else {
        return String::new();
    };
    // (title, icon pixmap, icon name, tooltip text)
    parts
        .get(3)
        .and_then(|elem| cast::<String>(elem.as_ref()))
        .cloned()
        .unwrap_or_default()
}

fn execute_command(conn: &Connection, cmd: TrayCommand) {
    match cmd {
        TrayCommand::Activate { bus, path, x, y } => {
            item_call(conn, &bus, &path, "Activate", (x, y))
        }
        TrayCommand::SecondaryActivate { bus, path, x, y } => {
            item_call(conn, &bus, &path, "SecondaryActivate", (x, y))
        }
        TrayCommand::MenuEvent { bus, path, id } => {
            if !valid_bus_path(&bus, &path) {
                return;
            }
            let proxy = conn.with_proxy(&bus, &path, Duration::from_secs(2));
            let _: Result<(), dbus::Error> = proxy.method_call(
                "com.canonical.dbusmenu",
                "Event",
                (id, "clicked", Variant(0i32), 0u32),
            );
        }
        TrayCommand::AboutToShow { bus, path, id } => {
            if !valid_bus_path(&bus, &path) {
                return;
            }
            let proxy = conn.with_proxy(&bus, &path, Duration::from_secs(2));
            let _: Result<(i32,), dbus::Error> =
                proxy.method_call("com.canonical.dbusmenu", "AboutToShow", (id,));
        }
        TrayCommand::FetchMenu {
            bus,
            menu_path,
            reply,
        } => {
            let result = fetch_menu(conn, &bus, &menu_path);
            let _ = reply.send(result);
        }
        TrayCommand::FetchChildren {
            bus,
            menu_path,
            parent_id,
            reply,
        } => {
            let result = fetch_children(conn, &bus, &menu_path, parent_id);
            let _ = reply.send(result);
        }
    }
}

fn item_call<A: dbus::arg::AppendAll + Send>(
    conn: &Connection,
    bus: &str,
    path: &str,
    member: &str,
    args: A,
) {
    if !valid_bus_path(bus, path) {
        return;
    }
    let proxy = conn.with_proxy(bus, path, Duration::from_secs(2));
    let _: Result<(), dbus::Error> = proxy.method_call(ITEM_IFACE, member, args);
}

fn fetch_menu(conn: &Connection, bus: &str, menu_path: &str) -> Result<Vec<MenuEntry>, String> {
    fetch_children(conn, bus, menu_path, 0)
}

/// One level only (depth 1): full-tree fetches measured 1-2s on
/// Electron menus; submenu levels load on entry instead.
fn fetch_children(
    conn: &Connection,
    bus: &str,
    menu_path: &str,
    parent_id: i32,
) -> Result<Vec<MenuEntry>, String> {
    if !valid_bus_path(bus, menu_path) {
        return Err("invalid bus/path".to_string());
    }
    let proxy = conn.with_proxy(bus, menu_path, Duration::from_secs(3));
    // Populate lazily-built menus before asking for the layout.
    let _: Result<(i32,), dbus::Error> =
        proxy.method_call("com.canonical.dbusmenu", "AboutToShow", (parent_id,));
    let layout: Result<LayoutReply, dbus::Error> = proxy.method_call(
        "com.canonical.dbusmenu",
        "GetLayout",
        (parent_id, 1i32, Vec::<String>::new()),
    );
    let (_, root) = layout.map_err(|e| format!("GetLayout({parent_id}): {e}"))?;
    Ok(root.2.iter().filter_map(parse_menu_entry).collect())
}

fn parse_menu_entry(variant: &Variant<Box<dyn RefArg>>) -> Option<MenuEntry> {
    // Structs arrive as generic VecDeque refargs, not tuples:
    // (id, properties, children) by position.
    let parts = cast::<VecDeque<Box<dyn RefArg>>>(variant.0.as_ref())?;
    let id = cast::<i32>(parts.front()?.as_ref())?;
    let props = cast::<PropsMap>(parts.get(1)?.as_ref())?;
    let children = cast::<Vec<Variant<Box<dyn RefArg>>>>(parts.get(2)?.as_ref())?;
    let label = get_str(props, "label").unwrap_or_default();
    let icon_name = get_str(props, "icon-name").unwrap_or_default();
    let enabled = props
        .get("enabled")
        .and_then(|v| cast::<bool>(v.0.as_ref()))
        .copied()
        .unwrap_or(true);
    let type_str = get_str(props, "type").unwrap_or_default();
    let separator = type_str == "separator"
        || props
            .get("separator")
            .and_then(|v| cast::<bool>(v.0.as_ref()))
            .copied()
            .unwrap_or(false);
    let checked = props
        .get("toggle-state")
        .and_then(|v| cast::<i32>(v.0.as_ref()))
        .copied()
        .unwrap_or(0)
        == 1;
    let has_children = !children.is_empty() || props.contains_key("children-display");
    Some(MenuEntry {
        id: *id,
        label,
        icon_name,
        enabled,
        separator,
        checked,
        has_children,
        children: children.iter().filter_map(parse_menu_entry).collect(),
    })
}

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
