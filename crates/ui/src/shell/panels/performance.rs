//! Performance panel (`PerformancePanel.qml`): CPU/RAM/GPU rows
//! with segmented bars. Card 576 wide, TL+BR chamfer, right edge at
//! the indicator. The power-profile selector stays dormant in QML,
//! so it is not rendered (see the QML comments).

use egui::{Color32, Painter, Rect, Ui, pos2, vec2};

use super::{PANEL_TOP, card_frame, inner};
use crate::shapes;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::model::{self, GpuView, PerformanceView};
use crate::shell::widgets::{paint_wrapped, separator, text_left, wrapped_height};
use crate::theme::{FONT_BODY, FONT_DETAIL, SPACE_MD, SPACE_SM, text, text_medium};

const WIDTH: f32 = 576.0;
const PADDING: f32 = SPACE_MD;
const LABEL_COL: f32 = 160.0;
const GHOST_ALPHA: f32 = 0.2;
const ROW_H: f32 = crate::theme::ROW_DOUBLE;

fn severity_color(pct: f64, palette: crate::theme::Palette) -> Color32 {
    if pct >= 90.0 {
        palette.tertiary
    } else if pct >= 71.0 {
        palette.warning
    } else {
        palette.primary
    }
}

fn fill_text_color(pct: f64, palette: crate::theme::Palette) -> Color32 {
    if pct >= 90.0 {
        palette.text
    } else {
        palette.background
    }
}

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_performance {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let perf = app.perf.clone().unwrap_or_default();
    let gpu = app.gpu.clone().unwrap_or_default();
    let inner_w = WIDTH - 2.0 * PADDING;
    let error = app.perf_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_BODY)))
        .unwrap_or(0.0);
    let mut content_h =
        ROW_H + SPACE_SM + 1.0 + SPACE_SM + ROW_H + SPACE_SM + 1.0 + SPACE_SM + ROW_H;
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
    let usage_h = usage::height(app.usage.as_ref());
    content_h += usage_h;
    let card_h = content_h + 2.0 * PADDING;
    let x = (app.bar_rects.perf.max.x - WIDTH).max(screen.min.x);
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(WIDTH, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let body = inner(rect, PADDING);
    let mut y = body.min.y;
    let bar_x = body.min.x + LABEL_COL + SPACE_SM;
    let bar_w = inner_w - LABEL_COL - SPACE_SM;

    paint_cpu_row(app, &painter, body.min.x, y, bar_x, bar_w, &perf);
    y += ROW_H + SPACE_SM;
    separator(
        &painter,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
        palette.muted,
    );
    y += 1.0 + SPACE_SM;
    paint_ram_row(app, &painter, body.min.x, y, bar_x, bar_w, &perf);
    y += ROW_H + SPACE_SM;
    separator(
        &painter,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
        palette.muted,
    );
    y += 1.0 + SPACE_SM;
    paint_gpu_row(app, &painter, body.min.x, y, bar_x, bar_w, &gpu);
    y += ROW_H;
    usage::paint(app.usage.as_ref(), palette, &painter, body, y);
    y += usage_h;
    if let Some(error) = &error {
        y += SPACE_SM;
        paint_wrapped(
            &painter,
            pos2(body.min.x, y),
            inner_w,
            error,
            &text(FONT_BODY),
            palette.tertiary,
        );
    }
}

fn row_labels(
    painter: &Painter,
    x: f32,
    y: f32,
    title: &str,
    subtitle: &str,
    palette: crate::theme::Palette,
) {
    let title_font = text(FONT_BODY);
    let sub_font = text_medium(FONT_DETAIL);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let total = title_h + sub_h;
    let ty = y + (ROW_H - total) / 2.0;
    let title = shapes::elide_right(painter, title, &title_font, LABEL_COL);
    text_left(
        painter,
        x,
        ty + title_h / 2.0,
        &title,
        &title_font,
        palette.text,
    );
    let subtitle = shapes::elide_right(painter, subtitle, &sub_font, LABEL_COL);
    text_left(
        painter,
        x,
        ty + title_h + sub_h / 2.0,
        &subtitle,
        &sub_font,
        palette.muted,
    );
}

/// `PerformanceBar.qml`: alt-surface track, contiguous coloured
/// segments from the left, centred value text painted twice (once
/// in Theme.text on the track, once clipped to the fill in the
/// contrast colour).
fn paint_bar(
    painter: &Painter,
    rect: Rect,
    segments: &[(f64, Color32)],
    overlay: &str,
    overlay_pct: f64,
    palette: crate::theme::Palette,
) {
    shapes::fill_rect(painter, rect, palette.alt_surface);
    let mut fill_end = 0.0f32;
    let mut solid_end = 0.;
    for (frac, color) in segments {
        let w = rect.width() * (*frac).clamp(0.0, 1.0) as f32;
        if w > 0.0 {
            shapes::fill_rect(
                painter,
                Rect::from_min_size(
                    pos2(rect.min.x + fill_end, rect.min.y),
                    vec2(w, rect.height()),
                ),
                *color,
            );
            fill_end += w;
        }
        // Dim segments need the same light text as the empty track.
        if color.is_opaque() {
            solid_end = fill_end;
        }
    }
    let font = text(FONT_BODY);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        overlay,
        font.clone(),
        palette.text,
    );
    if solid_end > 0.0 {
        let clipped = painter.with_clip_rect(Rect::from_min_size(
            rect.min,
            vec2(solid_end, rect.height()),
        ));
        clipped.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            overlay,
            font,
            fill_text_color(overlay_pct, palette),
        );
    }
}

mod usage;
pub(in crate::shell) use usage::Usage;
mod rows;
use rows::*;
