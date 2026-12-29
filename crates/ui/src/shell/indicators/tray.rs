use super::*;

/// Tray segment (`Tray.qml`): 32px cells, spacing 8, right inset 12,
/// square surface with bottom-only border. Icons come from the
/// item pixmap when present, else the themed icon name; symbolic
/// icons (name ends `-symbolic`) are tinted Theme.text (QML
/// colourization). Clicks: left activate (or menu when onlyMenu),
/// right menu, middle secondary-activate.
pub fn paint_tray(app: &mut ShellApp, ui: &mut Ui, output: &str) {
    let segment = app.bar_rects.tray;
    if segment.width() <= 0.0 {
        return;
    }
    let palette = app.tokens.palette;
    let painter = ui.painter().clone();
    fill_panel(&painter, segment, CornerCuts::NONE, 0.0, palette.surface);
    let items: Vec<zerodyne_core::tray::TrayItem> = app
        .tray_items
        .iter()
        .filter(|item| item.status != "Passive")
        .cloned()
        .collect();
    let origin = app
        .hypr
        .monitors
        .iter()
        .find(|m| m.name == output)
        .map(|m| (m.x as i32, m.y as i32))
        .unwrap_or((0, 0));
    for (index, item) in items.iter().enumerate() {
        let cell = Rect::from_min_size(
            pos2(
                segment.min.x + index as f32 * (32.0 + SPACE_XS),
                segment.min.y,
            ),
            vec2(32.0, BAR_HEIGHT),
        );
        let resp = ui
            .interact(
                cell,
                egui::Id::unique(("tray-item", item.bus_name.as_str(), item.path.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            crate::shapes::fill_rect(&painter, cell, palette.alt_surface);
        }
        paint_tray_icon(app, ui, cell.center(), item);
        let gx = origin.0 + cell.center().x as i32;
        let gy = origin.1 + cell.center().y as i32;
        if resp.clicked_by(PointerButton::Middle) {
            if let Some(handle) = &app.tray_handle {
                handle.secondary_activate(&item.bus_name, &item.path, gx, gy);
            }
        } else if resp.clicked_by(PointerButton::Secondary) {
            app.toggle_tray_menu(item);
        } else if resp.clicked_by(PointerButton::Primary) {
            if item.only_menu {
                app.toggle_tray_menu(item);
            } else {
                // Activating an item is an outside-the-card click:
                // close any open tray menu first.
                if app.tray_menu_open {
                    app.tray_menu_open = false;
                    app.tray_menu = None;
                }
                if let Some(handle) = &app.tray_handle {
                    handle.activate(&item.bus_name, &item.path, gx, gy);
                }
            }
        }
        if !item.tooltip.is_empty() && resp.hovered() {
            resp.clone().on_hover_text(item.tooltip.clone());
        }
    }
    // Border last (QML Border overlays the cells): the bottom ring
    // must stay continuous over cell hover fills.
    panel_border(
        &painter,
        segment,
        CornerCuts::NONE,
        0.0,
        2.0,
        Sides::BOTTOM_ONLY,
        palette.primary,
    );
}

fn paint_tray_icon(
    app: &mut ShellApp,
    ui: &Ui,
    center: egui::Pos2,
    item: &zerodyne_core::tray::TrayItem,
) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    // NeedsAttention items (e.g. Discord mentions) show their
    // attention icon (badge included), falling back to the normal one.
    let needs_attention = item.status == "NeedsAttention";
    let pixmap = if needs_attention {
        item.attention_pixmap.as_ref().or(item.icon_pixmap.as_ref())
    } else {
        item.icon_pixmap.as_ref()
    };
    let icon_name = if needs_attention && !item.attention_name.is_empty() {
        item.attention_name.as_str()
    } else {
        item.icon_name.as_str()
    };
    let symbolic = icon_name.ends_with("-symbolic");
    let tint = if symbolic {
        palette.text
    } else {
        egui::Color32::WHITE
    };
    let rect = Rect::from_center_size(center, egui::Vec2::splat(TRAY_SIZE));
    if let Some((w, h, data)) = pixmap
        && *w > 0
        && *h > 0
        && data.len() >= (*w as usize) * (*h as usize) * 4
        && let Some(texture) = pixmap_texture(
            app,
            ui.ctx(),
            item,
            if item.status == "NeedsAttention" && item.attention_pixmap.is_some() {
                "attention"
            } else {
                "icon"
            },
            *w,
            *h,
            data,
        )
    {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
        return;
    }
    if !icon_name.is_empty()
        && let Some(texture) = themed_texture(app, ui.ctx(), icon_name)
    {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

fn pixmap_texture(
    app: &mut ShellApp,
    ctx: &egui::Context,
    item: &zerodyne_core::tray::TrayItem,
    kind: &str,
    width: i32,
    height: i32,
    data: &[u8],
) -> Option<egui::TextureId> {
    // Keyed by content hash: pixmaps change in place (Discord's
    // mention badge appears/clears at the same size), and the
    // normal vs attention pixmaps must never share an entry.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let key = format!(
        "traypix:{kind}:{}:{}:{}x{}:{hash:016x}",
        item.bus_name, item.path, width, height
    );
    let prefix = format!("traypix:{kind}:{}:{}:", item.bus_name, item.path);
    app.icon_textures
        .retain(|existing, _| !existing.starts_with(&prefix));
    if let Some(handle) = app.icon_textures.get(&key) {
        return Some(handle.id());
    }
    // SNI pixmaps are big-endian ARGB32, straight alpha (spec +
    // quickshell's dbus_item_types.cpp byte-swap): wire bytes are
    // [A, R, G, B] per pixel. (The old BGRA+unmultiply guess turned
    // Discord's red badge into a white/grey square.)
    let (w, h) = (width as usize, height as usize);
    let mut pixels = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let (a, r, g, b) = (
            data[i * 4],
            data[i * 4 + 1],
            data[i * 4 + 2],
            data[i * 4 + 3],
        );
        pixels[i * 4] = r;
        pixels[i * 4 + 1] = g;
        pixels[i * 4 + 2] = b;
        pixels[i * 4 + 3] = a;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
    let handle = ctx.load_texture(&key, image, crate::shell::widgets::smooth_options());
    app.icon_textures.insert(key, handle.clone());
    Some(handle.id())
}

fn themed_texture(app: &mut ShellApp, ctx: &egui::Context, name: &str) -> Option<egui::TextureId> {
    let stem = name.rsplit('/').next().unwrap_or(name);
    let key = format!("trayname:{stem}");
    if let Some(handle) = app.icon_textures.get(&key) {
        return Some(handle.id());
    }
    let path = zerodyne_core::desktop::resolve_icon(name)?;
    let handle = crate::shell::panels::launcher::load_icon_texture(ctx, &path, &key)?;
    app.icon_textures.insert(key, handle.clone());
    Some(handle.id())
}
