//! Tray menu card (`TrayMenu.qml`): stack-based dbusmenu levels,
//! back row at depth > 0, 32px rows, 12px separators, check glyphs,
//! `›` submenu affordance, "No actions" empty state. Width floored
//! at 256, height capped at 320, right edge at the tray's right edge.

use egui::{Color32, Id, Rect, Sense, Ui, pos2, vec2};
use zerodyne_core::tray::MenuEntry;

use super::{PANEL_TOP, card_frame, inner};
use crate::icons;
use crate::shapes;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{icon, text_center, text_left};
use crate::theme::{FONT_LG, FONT_SM, SPACE_SM, SPACE_XS, text};

const PADDING: f32 = SPACE_SM; // 12
const ROW_H: f32 = 32.0;
const SEP_H: f32 = 12.0;
const MIN_W: f32 = 256.0;
const MAX_H: f32 = 320.0;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.tray_menu_open {
        return;
    }
    let Some(menu) = app.tray_menu.clone() else {
        return;
    };
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let entries = menu.current().to_vec();
    let depth = menu.depth();
    let back_title = if depth > 1 {
        menu.stack_labels.last().cloned().unwrap_or_default()
    } else {
        String::new()
    };

    let label_font = text(FONT_SM);
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), label_font.clone(), palette.text)
        .size()
        .y;
    let row_h = |entry: &MenuEntry| if entry.separator { SEP_H } else { ROW_H };
    let mut content_h = 0.0f32;
    if depth > 1 {
        content_h += ROW_H;
    }
    if entries.is_empty() {
        content_h += label_h + SPACE_XS;
    } else {
        content_h += entries.iter().map(&row_h).sum::<f32>();
    }
    let inner_w = compute_inner_w(&painter, &entries, &label_font).max(MIN_W - 2.0 * PADDING);
    let inner_h = content_h.min(MAX_H - 2.0 * PADDING);
    let card_w = inner_w + 2.0 * PADDING;
    let card_h = inner_h + 2.0 * PADDING;
    let x = (app.bar_rects.tray.max.x - card_w).max(screen.min.x);
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let body = inner(rect, PADDING);
    let clip = painter.with_clip_rect(body);

    let overflow = content_h > inner_h;
    let max_scroll = (content_h - inner_h).max(0.0);
    app.tray_menu_scroll = app.tray_menu_scroll.clamp(0.0, max_scroll);
    let _card_resp = ui.interact(body, Id::unique("tray-menu-viewport"), Sense::click());
    let pointer_in = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| body.contains(pos));
    if overflow && pointer_in {
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if wheel != 0.0 {
            app.tray_menu_scroll = (app.tray_menu_scroll - wheel).clamp(0.0, max_scroll);
        }
    }

    let mut y = body.min.y - app.tray_menu_scroll;
    if depth > 1 {
        let back_rect = Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, ROW_H));
        if back_rect.intersects(body) {
            let resp = ui
                .interact(back_rect, Id::unique("tray-menu-back"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                shapes::fill_rect(&clip, back_rect, palette.alt_surface);
            }
            text_left(
                &clip,
                body.min.x + SPACE_SM,
                back_rect.center().y,
                "‹",
                &text(FONT_LG),
                palette.muted,
            );
            let title = shapes::elide_right(
                &clip,
                &back_title,
                &label_font,
                (inner_w - SPACE_SM - 28.0).max(0.0),
            );
            text_left(
                &clip,
                body.min.x + SPACE_SM + 20.0 + SPACE_XS,
                back_rect.center().y,
                &title,
                &label_font,
                palette.text,
            );
            if resp.clicked() {
                if let Some(state) = &mut app.tray_menu {
                    state.levels.pop();
                    state.stack_labels.pop();
                }
                app.tray_menu_scroll = 0.0;
                return;
            }
        }
        y += ROW_H;
    }

    if entries.is_empty() {
        text_left(
            &clip,
            body.min.x + SPACE_SM,
            y + label_h / 2.0,
            "No actions",
            &label_font,
            palette.muted,
        );
        return;
    }

    for entry in &entries {
        let h = row_h(entry);
        let row_rect = Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, h));
        if row_rect.intersects(body) {
            paint_entry(app, ui, &clip, row_rect, entry);
        }
        y += h;
        if app.tray_menu.is_none() {
            return; // activated/closed mid-paint
        }
    }

    if overflow {
        let thumb_h = (inner_h * inner_h / content_h).clamp(24.0, inner_h);
        let thumb_y = body.min.y + (app.tray_menu_scroll / content_h) * inner_h;
        shapes::fill_rect(
            &painter,
            Rect::from_min_size(pos2(body.max.x - 2.0, thumb_y), vec2(2.0, thumb_h)),
            palette.text,
        );
    }
}

fn compute_inner_w(painter: &egui::Painter, entries: &[MenuEntry], font: &egui::FontId) -> f32 {
    let mut widest = 0.0f32;
    for entry in entries {
        if entry.separator {
            continue;
        }
        let mut w = 2.0 * SPACE_SM + shapes::text_width(painter, &entry.label, font);
        if entry.checked {
            w += 14.0 + SPACE_XS;
        }
        if !entry.icon_name.is_empty() {
            w += 16.0 + SPACE_XS;
        }
        if entry.has_children {
            w += 20.0 + SPACE_XS;
        }
        widest = widest.max(w);
    }
    widest
}

fn paint_entry(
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
            pos2(x + 7.0, cy),
            14.0,
            tint(palette.text),
        );
        x += 14.0 + SPACE_XS;
    }
    if !entry.icon_name.is_empty() {
        let key = format!("menuicon:{}", entry.icon_name);
        let texture = themed_icon(app, ui.ctx(), &entry.icon_name, &key);
        if let Some(texture) = texture {
            painter.image(
                texture,
                Rect::from_center_size(pos2(x + 8.0, cy), vec2(16.0, 16.0)),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                tint(egui::Color32::WHITE),
            );
        }
        x += 16.0 + SPACE_XS;
    }
    let has_children = entry.has_children;
    let avail_end = rect.max.x - SPACE_SM - if has_children { 20.0 + SPACE_XS } else { 0.0 };
    let label = shapes::elide_right(
        painter,
        &entry.label,
        &text(FONT_SM),
        (avail_end - x).max(0.0),
    );
    text_left(painter, x, cy, &label, &text(FONT_SM), tint(palette.text));
    if has_children {
        text_left(
            painter,
            rect.max.x - SPACE_SM - 20.0,
            cy,
            "›",
            &text(FONT_LG),
            tint(palette.muted),
        );
    }
    let _ = text_center;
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
