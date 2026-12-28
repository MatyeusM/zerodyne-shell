use super::*;

pub(super) fn install_matches(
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

pub(super) fn install_watcher_dispatcher(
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

pub(super) fn emit_items_changed(conn: &Connection, registry: &Arc<Mutex<Registry>>) {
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

pub(super) fn emit_signal(conn: &Connection, member: &str, service: &str) {
    let msg = dbus::Message::signal(&WATCHER_PATH.into(), &WATCHER_IFACE.into(), &member.into())
        .append1(service.to_string());
    let _ = conn.send(msg);
}

fn error_reply(msg: &dbus::Message, name: &str) -> dbus::Message {
    let description = std::ffi::CString::new("tray watcher error").unwrap_or_default();
    msg.error(&name.into(), &description)
}
