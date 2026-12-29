use super::*;

pub(super) fn compute_inner_w(
    painter: &egui::Painter,
    entries: &[MenuEntry],
    font: &egui::FontId,
) -> f32 {
    let mut widest = 0.0f32;
    for entry in entries {
        if entry.separator {
            continue;
        }
        let mut w = 2.0 * SPACE_SM + shapes::text_width(painter, &entry.label, font);
        if entry.checked {
            w += ICON_ACTION + SPACE_XS;
        }
        if !entry.icon_name.is_empty() {
            w += ICON_ACTION + SPACE_XS;
        }
        if entry.has_children {
            w += CHEVRON + SPACE_XS;
        }
        widest = widest.max(w);
    }
    widest
}

pub(super) fn paint_entry(
    app: &mut ShellApp,
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    entry: &MenuEntry,
) {
    let palette = app.tokens.palette;
    if entry.separator {
        let y = rect.center().y;
        painter.line_segment(
            [pos2(rect.min.x, y), pos2(rect.max.x, y)],
            egui::Stroke::new(1.0, palette.muted),
        );
        return;
    }
    let enabled = entry.enabled;
    let resp = if enabled {
        Some(
            ui.interact(
                rect,
                Id::unique(("tray-menu-entry", entry.id)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand),
        )
    } else {
        None
    };
    let hovered = resp.as_ref().is_some_and(|r| r.hovered());
    let cx = rect.min.x + SPACE_SM;
    let cy = rect.center().y;
    let mut x = cx;
    if hovered {
        shapes::fill_rect(painter, rect, palette.alt_surface);
    }
    let alpha = if enabled { 1.0 } else { 0.45 };
    let tint = |c: Color32| crate::color::with_alpha(c, alpha * (c.a() as f32 / 255.0));
    if entry.checked {
        icon(
            app,
            painter,
            icons::CHECK,
            pos2(x + ICON_ACTION / 2.0, cy),
            ICON_ACTION,
            tint(palette.text),
        );
        x += ICON_ACTION + SPACE_XS;
    }
    if !entry.icon_name.is_empty() {
        let key = format!("menuicon:{}", entry.icon_name);
        let texture = themed_icon(app, ui.ctx(), &entry.icon_name, &key);
        if let Some(texture) = texture {
            painter.image(
                texture,
                Rect::from_center_size(
                    pos2(x + ICON_ACTION / 2.0, cy),
                    vec2(ICON_ACTION, ICON_ACTION),
                ),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                tint(egui::Color32::WHITE),
            );
        }
        x += ICON_ACTION + SPACE_XS;
    }
    let has_children = entry.has_children;
    let avail_end = rect.max.x
        - SPACE_SM
        - if has_children {
            CHEVRON + SPACE_XS
        } else {
            0.0
        };
    let label = shapes::elide_right(
        painter,
        &entry.label,
        &text(FONT_BODY),
        (avail_end - x).max(0.0),
    );
    text_left(painter, x, cy, &label, &text(FONT_BODY), tint(palette.text));
    if has_children {
        icon(
            app,
            painter,
            icons::CHEVRON_RIGHT,
            pos2(rect.max.x - SPACE_SM - CHEVRON / 2.0, cy),
            CHEVRON,
            tint(palette.muted),
        );
    }
    if resp.as_ref().is_some_and(|r| r.clicked()) {
        if has_children {
            // Stale-while-revalidate: a cached level (from a previous
            // visit) displays instantly; the fresh fetch replaces it
            // on reply only when it differs.
            let depth = app.tray_menu.as_ref().map(|s| s.levels.len()).unwrap_or(1);
            let cached = app.tray_menu.as_ref().and_then(|state| {
                app.tray_menu_cache
                    .get(&(state.bus.clone(), state.menu_path.clone()))
                    .and_then(|levels| levels.get(&entry.id))
                    .cloned()
            });
            if app.tray_submenu_rx.is_none()
                && let Some(handle) = &app.tray_handle
            {
                let cloned = app
                    .tray_menu
                    .as_ref()
                    .map(|m| (m.bus.clone(), m.menu_path.clone()));
                if let Some((bus, menu_path)) = cloned {
                    let (tx, rx) = std::sync::mpsc::channel();
                    handle.fetch_children(&bus, &menu_path, entry.id, tx);
                    app.tray_submenu_rx = Some(rx);
                    app.tray_submenu_pending = Some((entry.id, entry.label.clone(), depth));
                }
            }
            if let Some(entries) = cached
                && let Some(state) = &mut app.tray_menu
            {
                state.levels.push(entries);
                state.stack_labels.push(entry.label.clone());
                app.tray_menu_scroll = 0.0;
            }
        } else {
            if let Some(handle) = &app.tray_handle
                && let Some(state) = &app.tray_menu
            {
                handle.menu_event(&state.bus, &state.menu_path, entry.id);
            }
            app.tray_menu = None;
            app.tray_menu_open = false;
        }
    }
}

fn themed_icon(
    app: &mut ShellApp,
    ctx: &egui::Context,
    name: &str,
    key: &str,
) -> Option<egui::TextureId> {
    if let Some(handle) = app.icon_textures.get(key) {
        return Some(handle.id());
    }
    let path = zerodyne_core::desktop::resolve_icon(name)?;
    let handle = crate::shell::panels::launcher::load_icon_texture(ctx, &path, key)?;
    app.icon_textures.insert(key.to_string(), handle.clone());
    Some(handle.id())
}
