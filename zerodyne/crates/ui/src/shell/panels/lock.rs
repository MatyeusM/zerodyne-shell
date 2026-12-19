//! Session lock view (`LockView.qml`): dark surfaces everywhere,
//! the main output (largest) shows the fitted clock header over a
//! dimmed crystal backdrop plus the password field. Every surface
//! carries the (invisible on dark outputs) field so typing lands
//! in the shared password buffer regardless of pointer position.
//! Authentication runs in-process via PAM (`core::pam`); there is
//! deliberately no Escape/unlock affordance in the UI.

use egui::{Color32, FontId, Painter, Rect, Ui, pos2, vec2};

use super::super::wallpaper;
use crate::shell::ShellApp;
use crate::shell::widgets::text_center;
use crate::shell::worker::spawn_pam;
use crate::theme::{
    FONT_SM, LOCK_DATE, LOCK_DAY, LOCK_HEADER_WIDTH, LOCK_TIME, SPACE_LG, SPACE_MD, SPACE_SM, mono,
    text,
};

const TIME_ROW_H: f32 = 113.0;
const DAY_ROW_H: f32 = 53.0;
const DATE_ROW_H: f32 = 50.0;
const HEADER_H: f32 = TIME_ROW_H + DAY_ROW_H + DATE_ROW_H; // 216
const FIELD_W: f32 = 320.0;
const FIELD_H: f32 = 44.0;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, rect: Rect, main: bool) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    crate::shapes::fill_rect(&painter, rect, palette.background);
    if !main {
        // Dark surface: invisible field only (focus + typing).
        let field_rect = field_rect(rect, header_top(rect));
        paint_field(app, ui, field_rect, false);
        return;
    }

    // Backdrop crystal at 22% opacity under a 55% background dim.
    let side = rect.width().min(rect.height()) / 3.0;
    if side > 0.0 {
        let px = ((side * ui.ctx().pixels_per_point() * 2.0).ceil() as u32).clamp(16, 2048);
        if let Some(texture) = wallpaper::crystal_texture(app, ui.ctx(), px) {
            painter.image(
                texture.id(),
                Rect::from_center_size(rect.center(), vec2(side, side)),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                crate::color::with_alpha(Color32::WHITE, 0.22),
            );
        }
    }
    crate::shapes::fill_rect(
        &painter,
        rect,
        crate::color::with_alpha(palette.background, 0.55),
    );

    let now = zerodyne_core::clock::now();
    let top = header_top(rect);
    let cx = rect.center().x;

    // Header rows fitted to one common width so the block reads as
    // a rectangle. Qt's constants made all three natural widths
    // equal (5.28em); egui's metrics differ, so measure at runtime
    // and letter-space every row to the widest (token as floor).
    let time_text = format!("{:02}:{:02}", now.hour, now.minute);
    let day_text = zerodyne_core::clock::WEEKDAY_NAMES_UPPER[(now.weekday as usize) % 7];
    let date_text = format!(
        "{} {} {}",
        now.day,
        zerodyne_core::clock::MONTH_NAMES_SHORT[(now.month.saturating_sub(1) as usize) % 12],
        now.year
    );
    let (time_font, day_font, date_font) = (text(LOCK_TIME), text(LOCK_DAY), text(LOCK_DATE));
    let fitted_w = [
        crate::shapes::text_width(&painter, &time_text, &time_font),
        crate::shapes::text_width(&painter, day_text, &day_font),
        crate::shapes::text_width(&painter, &date_text, &date_font),
        LOCK_HEADER_WIDTH,
    ]
    .into_iter()
    .fold(0.0f32, f32::max);
    paint_fitted(
        &painter,
        cx,
        top + TIME_ROW_H / 2.0,
        &time_text,
        &time_font,
        palette.primary,
        fitted_w,
    );
    paint_fitted(
        &painter,
        cx,
        top + TIME_ROW_H + DAY_ROW_H / 2.0,
        day_text,
        &day_font,
        palette.text,
        fitted_w,
    );
    paint_fitted(
        &painter,
        cx,
        top + TIME_ROW_H + DAY_ROW_H + DATE_ROW_H / 2.0,
        &date_text,
        &date_font,
        palette.text,
        fitted_w,
    );

    let field_rect = field_rect(rect, top);
    paint_field(app, ui, field_rect, true);

    if let Some(failure) = &app.lock_failure {
        let fail_font = text(FONT_SM);
        let y = field_rect.max.y + SPACE_SM;
        text_center(
            &painter,
            Rect::from_min_size(pos2(rect.min.x, y), vec2(rect.width(), 20.0)),
            failure,
            &fail_font,
            palette.tertiary,
        );
    }
}

fn header_top(rect: Rect) -> f32 {
    (rect.height() / 3.0 - HEADER_H / 2.0).max(SPACE_LG) + rect.min.y
}

fn field_rect(screen: Rect, header_top: f32) -> Rect {
    let top = header_top + HEADER_H + SPACE_MD + 16.0; // header + Spacing.xl(48) approx
    Rect::from_min_size(
        pos2(screen.center().x - FIELD_W / 2.0, top),
        vec2(FIELD_W, FIELD_H),
    )
}

/// Password interception + dots. Manual key/text handling (no
/// TextEdit widget): every lock surface intercepts keys into the
/// shared buffer like the QML fields, but nothing renders on the
/// dark surfaces — no placeholder, no caret. On the main surface
/// the field (fill + dots) appears only once typing has begun,
/// matching QML's opacity rule.
fn paint_field(app: &mut ShellApp, ui: &mut Ui, rect: Rect, main: bool) {
    if !app.lock_authenticating {
        let events = ui.input(|input| input.events.clone());
        let mut enter = false;
        for event in &events {
            match event {
                egui::Event::Text(text) => {
                    for ch in text.chars().filter(|c| !c.is_control()) {
                        app.lock_password.push(ch);
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    app.lock_password.pop();
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    repeat: false,
                    ..
                } => {
                    enter = true;
                    break;
                }
                _ => {}
            }
        }
        if enter {
            submit(app);
        }
    }
    if main && !app.lock_password.is_empty() {
        let palette = app.tokens.palette;
        let painter = ui.painter().clone();
        let hovered = ui
            .input(|input| input.pointer.latest_pos())
            .is_some_and(|pos| rect.contains(pos));
        crate::shapes::fill_rect(
            &painter,
            rect,
            if hovered {
                palette.surface
            } else {
                palette.alt_surface
            },
        );
        let font = mono(FONT_SM);
        let dot_advance = crate::shapes::text_width(&painter, "●", &font);
        let spacing = dot_advance * 0.33;
        let count = app.lock_password.chars().count();
        let total = count as f32 * dot_advance + (count.saturating_sub(1) as f32) * spacing;
        let mut x = rect.center().x - total / 2.0;
        for _ in 0..count {
            painter.text(
                pos2(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                "●",
                font.clone(),
                palette.text,
            );
            x += dot_advance + spacing;
        }
    }
}

fn submit(app: &mut ShellApp) {
    if !app.pam_configured {
        app.lock_failure = Some("No PAM stack configured".to_string());
        return;
    }
    if app.lock_authenticating || app.lock_password.is_empty() {
        return;
    }
    let password = std::mem::take(&mut app.lock_password);
    eprintln!(
        "zerodyne: lock submit user={} len={}",
        zerodyne_core::pam::current_user(),
        password.len()
    );
    app.lock_authenticating = true;
    app.lock_failure = None;
    spawn_pam(
        app.worker_tx.clone(),
        zerodyne_core::pam::current_user(),
        password,
    );
}

/// Paint `text` centred at `center_x`, letter-spaced (tracking)
/// so the ink spans `target_width`. The manual per-char layout
/// has no trailing spacing after the last glyph, so starting at
/// `center_x - total/2` puts the ink centre exactly on the axis
/// (Qt needed a half-spacing shift; copied here it shoved rows
/// with large tracking — e.g. FRIDAY — to the right).
fn paint_fitted(
    painter: &Painter,
    center_x: f32,
    cy: f32,
    text: &str,
    font: &FontId,
    color: Color32,
    target_width: f32,
) {
    let count = text.chars().count().max(1);
    let text_w = crate::shapes::text_width(painter, text, font);
    let spacing = if count > 1 {
        ((target_width - text_w) / (count - 1) as f32).max(0.0)
    } else {
        0.0
    };
    let total = text_w + spacing * (count - 1) as f32;
    let mut x = center_x - total / 2.0;
    for ch in text.chars() {
        let s = ch.to_string();
        let w = crate::shapes::text_width(painter, &s, font);
        painter.text(
            pos2(x, cy),
            egui::Align2::LEFT_CENTER,
            s,
            font.clone(),
            color,
        );
        x += w + spacing;
    }
}
