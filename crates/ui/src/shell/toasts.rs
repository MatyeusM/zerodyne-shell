//! Notification toasts (`NotificationToasts.qml` +
//! `NotificationCard.qml`): bottom-right column (16px margins, 12px
//! spacing, newest at the bottom growing upward), 384px cards,
//! BL chamfer, primary border (tertiary when critical), entry
//! animation y+opacity over 250/200ms. The host masks pointer
//! input to the painted card rects only.

use egui::{Color32, Id, Rect, Sense, Ui, pos2, vec2};

use super::ShellApp;
use super::border::{CornerCuts, fill_panel, panel_border};
use super::notifications::StoredNotification;
use super::widgets::{paint_wrapped, text_left, wrapped_height};
use crate::anim::ease_out_cubic;
use crate::color;
use crate::theme::{FONT_BODY, FONT_DETAIL, FONT_HEADING, SPACE_MD, SPACE_SM, SPACE_XXS, text};

const CARD_W: f32 = 384.0;
const PADDING: f32 = SPACE_SM; // 12
const MARGIN: f32 = SPACE_MD; // 16
const SPACING: f32 = SPACE_SM; // 12

struct CardLayout {
    id: u32,
    height: f32,
    app_h: f32,
    summary_h: f32,
}

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    app.toasts_rects.clear();
    app.notif_hovered = None;
    if app.notifications.is_empty() {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let inner_w = CARD_W - 2.0 * PADDING;

    let mut layouts: Vec<CardLayout> = Vec::new();
    let mut total_h = 0.0f32;
    for notif in &app.notifications {
        let app_h = if notif.app.is_empty() {
            0.0
        } else {
            painter
                .layout_no_wrap("Ag".to_string(), text(FONT_DETAIL), palette.text)
                .size()
                .y
        };
        let summary_h = wrapped_height(&painter, inner_w, &notif.summary, &text(FONT_HEADING));
        let body_h = if notif.body.is_empty() {
            0.0
        } else {
            wrapped_height(&painter, inner_w, &notif.body, &text(FONT_BODY))
        };
        let mut lines = 0;
        let mut h = 0.0f32;
        for (present, line_h) in [
            (!notif.app.is_empty(), app_h),
            (true, summary_h),
            (!notif.body.is_empty(), body_h),
        ] {
            if present {
                if lines > 0 {
                    h += SPACE_XXS;
                }
                h += line_h;
                lines += 1;
            }
        }
        let height = h + 2.0 * PADDING;
        total_h += if layouts.is_empty() {
            height
        } else {
            height + SPACING
        };
        layouts.push(CardLayout {
            id: notif.id,
            height,
            app_h,
            summary_h,
        });
    }

    let mut y = screen.max.y - MARGIN - total_h;
    let x = screen.max.x - MARGIN - CARD_W;
    let now = std::time::Instant::now();
    for layout in &layouts {
        let notif = app
            .notifications
            .iter()
            .find(|n| n.id == layout.id)
            .expect("layout from store");
        let age = now.duration_since(notif.born);
        let anim_t = (age.as_secs_f32() / 0.250).clamp(0.0, 1.0);
        let ease_y = ease_out_cubic(anim_t);
        let fade = ease_out_cubic((age.as_secs_f32() / 0.200).clamp(0.0, 1.0));
        let rect = Rect::from_min_size(
            pos2(x, y + (1.0 - ease_y) * (layout.height + SPACING)),
            vec2(CARD_W, layout.height),
        );
        let resp = ui
            .interact(rect, Id::unique(("toast", layout.id)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            app.notif_hovered = Some(layout.id);
        }
        let border_color = if notif.urgency == 2 {
            palette.tertiary
        } else {
            palette.primary
        };
        let with_alpha = |c: Color32| color::with_alpha(c, fade * (c.a() as f32 / 255.0));
        fill_panel(
            &painter,
            rect,
            CornerCuts::BL,
            SPACE_SM,
            with_alpha(palette.surface),
        );
        panel_border(
            &painter,
            rect,
            CornerCuts::BL,
            SPACE_SM,
            2.0,
            super::border::Sides::ALL,
            with_alpha(border_color),
        );
        paint_card_text(&painter, rect, notif, layout, palette, with_alpha);
        app.toasts_rects.push(rect);
        if resp.clicked() {
            app.activate_notification(layout.id);
            // Store changed under us; stop painting this frame.
            break;
        }
        y += layout.height + SPACING;
    }
    if app
        .notif_hovered
        .is_some_and(|id| !app.notifications.iter().any(|n| n.id == id))
    {
        app.notif_hovered = None;
    }
}

fn paint_card_text(
    painter: &egui::Painter,
    rect: Rect,
    notif: &StoredNotification,
    layout: &CardLayout,
    palette: crate::theme::Palette,
    with_alpha: impl Fn(Color32) -> Color32,
) {
    let mut ty = rect.min.y + PADDING;
    let tx = rect.min.x + PADDING;
    let inner_w = CARD_W - 2.0 * PADDING;
    if !notif.app.is_empty() {
        let label = crate::shapes::elide_right(painter, &notif.app, &text(FONT_DETAIL), inner_w);
        text_left(
            painter,
            tx,
            ty + layout.app_h / 2.0,
            &label,
            &text(FONT_DETAIL),
            with_alpha(palette.muted),
        );
        ty += layout.app_h + SPACE_XXS;
    }
    paint_wrapped(
        painter,
        pos2(tx, ty),
        inner_w,
        &notif.summary,
        &text(FONT_HEADING),
        with_alpha(palette.text),
    );
    ty += layout.summary_h;
    if !notif.body.is_empty() {
        ty += SPACE_XXS;
        paint_wrapped(
            painter,
            pos2(tx, ty),
            inner_w,
            &notif.body,
            &text(FONT_BODY),
            with_alpha(palette.muted),
        );
    }
}
