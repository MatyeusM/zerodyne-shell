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
use crate::theme::{FONT_SM, FONT_XS, SPACE_MD, SPACE_SM, mono, mono_regular, text};

const WIDTH: f32 = 576.0;
const PADDING: f32 = SPACE_MD;
const LABEL_COL: f32 = 160.0;
const ROW_H: f32 = 32.0;

fn severity_color(pct: f64, palette: crate::theme::Palette) -> Color32 {
    if pct >= 90.0 {
        palette.tertiary
    } else if pct >= 71.0 {
        palette.secondary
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
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_SM)))
        .unwrap_or(0.0);
    let mut content_h =
        ROW_H + SPACE_SM + 1.0 + SPACE_SM + ROW_H + SPACE_SM + 1.0 + SPACE_SM + ROW_H;
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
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
    if let Some(error) = &error {
        y += SPACE_SM;
        paint_wrapped(
            &painter,
            pos2(body.min.x, y),
            inner_w,
            error,
            &text(FONT_SM),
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
    let title_font = text(FONT_SM);
    let sub_font = mono_regular(FONT_XS);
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
    let mut first = true;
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
        if first {
            fill_end = fill_end.max(w);
            first = false;
        }
    }
    let font = mono(FONT_SM);
    let _cy = rect.center().y;
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        overlay,
        font.clone(),
        palette.text,
    );
    if fill_end > 0.0 {
        let clipped =
            painter.with_clip_rect(Rect::from_min_size(rect.min, vec2(fill_end, rect.height())));
        clipped.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            overlay,
            font,
            fill_text_color(overlay_pct, palette),
        );
    }
}

fn paint_cpu_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    perf: &PerformanceView,
) {
    let palette = app.tokens.palette;
    let title = if perf.cpu_name.is_empty() {
        "CPU".to_string()
    } else {
        perf.cpu_name.clone()
    };
    let subtitle = if !perf.connected() {
        "--".to_string()
    } else {
        let mut parts: Vec<String> = Vec::new();
        if let Some(temp) = perf.cpu_temp_c {
            parts.push(format!("{}°C", temp.round() as i64));
        }
        if perf.cpu_cores > 0 {
            parts.push(format!("{} C", perf.cpu_cores));
        }
        if parts.is_empty() {
            "--".to_string()
        } else {
            parts.join(" · ")
        }
    };
    row_labels(painter, x, y, &title, &subtitle, palette);
    let pct = perf.cpu_percent;
    let overlay = if perf.connected() {
        format!("{}%", pct.round() as i64)
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(pct / 100.0, severity_color(pct, palette))],
        &overlay,
        pct,
        palette,
    );
}

fn paint_ram_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    perf: &PerformanceView,
) {
    let palette = app.tokens.palette;
    let kb_to_gb = |kb: u64| model::fixed1(kb as f64 / 1_048_576.0);
    let subtitle = if !perf.connected() {
        "--".to_string()
    } else if perf.swap_total_kb > 0 {
        format!(
            "Swap {} GB · {} GB",
            kb_to_gb(perf.swap_total_kb),
            kb_to_gb(perf.mem_total_kb)
        )
    } else {
        format!("{} GB", kb_to_gb(perf.mem_total_kb))
    };
    row_labels(painter, x, y, "RAM", &subtitle, palette);

    let total = (perf.mem_total_kb + perf.swap_total_kb) as f64;
    let used_ram = perf.mem_total_kb.saturating_sub(perf.mem_avail_kb) as f64;
    let used_swap = perf.swap_total_kb.saturating_sub(perf.swap_free_kb) as f64;
    let solid = if total > 0.0 {
        (used_ram + used_swap) / total
    } else {
        0.0
    };
    let ghost = if total > 0.0 {
        perf.swap_free_kb as f64 / total
    } else {
        0.0
    };
    let sev = severity_color(perf.mem_percent, palette);
    let ghost_color = crate::color::with_alpha(sev, 0.2);
    let overlay = if perf.connected() {
        format!(
            "{} / {} GB",
            kb_to_gb((used_ram + used_swap) as u64),
            kb_to_gb(perf.mem_total_kb + perf.swap_total_kb)
        )
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(solid, sev), (ghost, ghost_color)],
        &overlay,
        perf.mem_percent,
        palette,
    );
}

fn paint_gpu_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    gpu: &GpuView,
) {
    let palette = app.tokens.palette;
    let title = if gpu.name.is_empty() {
        "GPU".to_string()
    } else {
        gpu.name.clone()
    };
    let subtitle = if !gpu.connected() {
        "--".to_string()
    } else {
        format!(
            "{}% · {}°C · {}W",
            gpu.util_pct.round() as i64,
            gpu.temp_c.round() as i64,
            gpu.power_w.round() as i64
        )
    };
    row_labels(painter, x, y, &title, &subtitle, palette);
    let overlay = if gpu.connected() {
        model::gb_text(gpu.vram_used_mb, gpu.vram_total_mb)
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(gpu.vram_pct / 100.0, severity_color(gpu.vram_pct, palette))],
        &overlay,
        gpu.vram_pct,
        palette,
    );
}
