//! Tray menu card (`TrayMenu.qml`): stack-based dbusmenu levels,
//! back row at depth > 0, 32px rows, 12px separators, check glyphs,
//! SVG submenu affordance, "No actions" empty state. Width floored
//! at 256, height capped at 320, right edge at the tray's right edge.

use egui::{Color32, Id, Rect, Sense, Ui, pos2, vec2};
use zerodyne_core::tray::MenuEntry;

use super::{PANEL_TOP, card_frame, inner};
use crate::icons;
use crate::shapes;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{icon, text_left};
use crate::theme::{FONT_BODY, ICON_ACTION, SPACE_SM, SPACE_XS, text};

mod entry;
use entry::{compute_inner_w, paint_entry};

const PADDING: f32 = SPACE_SM; // 12
const CHEVRON: f32 = ICON_ACTION;
const ROW_H: f32 = crate::theme::ROW_SINGLE;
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

    let label_font = text(FONT_BODY);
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
            icon(
                app,
                &clip,
                icons::CHEVRON_LEFT,
                pos2(body.min.x + SPACE_SM + CHEVRON / 2.0, back_rect.center().y),
                CHEVRON,
                palette.muted,
            );
            let title = shapes::elide_right(
                &clip,
                &back_title,
                &label_font,
                (inner_w - 2.0 * SPACE_SM - CHEVRON - SPACE_XS).max(0.0),
            );
            text_left(
                &clip,
                body.min.x + SPACE_SM + CHEVRON + SPACE_XS,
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
