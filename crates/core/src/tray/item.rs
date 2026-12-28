use super::*;

pub(super) type PropsMap = HashMap<String, Variant<Box<dyn RefArg>>>;

/// One SNI icon pixmap set entry: (width, height, ARGB bytes).
type PixmapSet = Vec<(i32, i32, Vec<u8>)>;
/// dbusmenu GetLayout reply: (revision, (id, properties, children)).
type LayoutReply = (u32, (i32, PropsMap, Vec<Variant<Box<dyn RefArg>>>));

pub(super) fn read_item(conn: &Connection, service: &str) -> Option<TrayItem> {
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

pub(super) fn execute_command(conn: &Connection, cmd: TrayCommand) {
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

pub(super) fn fetch_menu(
    conn: &Connection,
    bus: &str,
    menu_path: &str,
) -> Result<Vec<MenuEntry>, String> {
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
