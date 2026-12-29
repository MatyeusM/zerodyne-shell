//! Audio panel (`AudioPanel.qml`): output/input sliders and device
//! lists. Card 384 wide, TR+BL chamfer, left edge at the indicator.

use egui::{Id, Rect, Sense, Ui, pos2, vec2};

use super::{PANEL_TOP, card_frame, inner};
use crate::icons;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::model::AudioView;
use crate::shell::widgets::{
    self, icon, list_viewport, paint_wrapped, section_label, slider, text_left, text_right,
    wrapped_height,
};
use crate::shell::worker::ExecTag;
use crate::theme::{
    FONT_BODY, FONT_HEADING, ICON_DEVICE, SPACE_MD, SPACE_SM, SPACE_XS, text, text_medium,
};

const WIDTH: f32 = 384.0;
const PADDING: f32 = SPACE_MD;
const LIST_MAX_H: f32 = 192.0;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_audio {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let audio = app.audio.clone().unwrap_or_default();
    let connected = audio.connected();
    let out_muted = audio.out_muted();
    let input_muted = audio.input_muted_qml();

    let inner_w = WIDTH - 2.0 * PADDING;
    let header_font = text(FONT_HEADING);
    let header_h = painter
        .layout_no_wrap("Ag".to_string(), header_font.clone(), palette.text)
        .size()
        .y;
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), text(FONT_BODY), palette.text)
        .size()
        .y;
    let row_h = (label_h + SPACE_XS).max(crate::theme::ROW_SINGLE);
    let sinks_content_h = if audio.sinks.is_empty() {
        label_h
    } else {
        audio.sinks.len() as f32 * row_h
    };
    let sources_content_h = if audio.sources.is_empty() {
        label_h
    } else {
        audio.sources.len() as f32 * row_h
    };
    let sinks_h = sinks_content_h.min(LIST_MAX_H);
    let sources_h = sources_content_h.min(LIST_MAX_H);
    let error = app.audio_panel_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_BODY)))
        .unwrap_or(0.0);
    let slider_h = SPACE_MD;
    // Column spacing 12 between visible children.
    let sections: f32 = header_h
        + SPACE_SM
        + label_h
        + SPACE_SM
        + slider_h
        + SPACE_SM
        + sinks_h
        + SPACE_SM
        + 1.0
        + SPACE_SM
        + label_h
        + SPACE_SM
        + slider_h
        + SPACE_SM
        + sources_h
        + if error.is_some() {
            SPACE_SM + error_h
        } else {
            0.0
        };
    let card_h = sections + 2.0 * PADDING;
    let x = app.bar_rects.audio.min.x.max(screen.min.x);
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(WIDTH, card_h));
    card_frame(ui, app, rect, CornerCuts::TR_BL);
    let body = inner(rect, PADDING);
    let mut y = body.min.y;

    // Header: description (elided) vs volume percent.
    let pct_text = format!("{}%", audio.volume_pct);
    let pct_font = text(FONT_HEADING);
    let pct_w = crate::shapes::text_width(&painter, &pct_text, &pct_font);
    let desc = if audio.sink.description.is_empty() {
        "Audio".to_string()
    } else {
        audio.sink.description.clone()
    };
    let desc = crate::shapes::elide_right(
        &painter,
        &desc,
        &header_font,
        (inner_w - pct_w - SPACE_SM).max(0.0),
    );
    let cy = y + header_h / 2.0;
    text_left(&painter, body.min.x, cy, &desc, &header_font, palette.text);
    let pct_color = if out_muted {
        crate::color::with_alpha(palette.muted, 0.5)
    } else {
        palette.text
    };
    text_right(&painter, body.max.x, cy, &pct_text, &pct_font, pct_color);
    y += header_h + SPACE_SM;

    section_label(
        &painter,
        body.min.x,
        y + label_h / 2.0,
        "OUTPUT",
        palette.muted,
    );
    y += label_h + SPACE_SM;
    paint_slider(
        app,
        ui,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, slider_h)),
        audio.volume_pct as f32,
        connected && !out_muted,
        true,
    );
    y += slider_h + SPACE_SM;

    let mut scroll_out = app.scroll_audio_out;
    paint_device_list(
        app,
        ui,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, sinks_h)),
        row_h,
        label_h,
        &mut scroll_out,
        "audio-sinks",
        &audio,
        true,
    );
    app.scroll_audio_out = scroll_out;
    y += sinks_h + SPACE_SM;

    widgets::separator(
        &painter,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
        palette.muted,
    );
    y += 1.0 + SPACE_SM;

    section_label(
        &painter,
        body.min.x,
        y + label_h / 2.0,
        "INPUT",
        palette.muted,
    );
    y += label_h + SPACE_SM;
    paint_slider(
        app,
        ui,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, slider_h)),
        audio.input_volume_pct as f32,
        !input_muted,
        false,
    );
    y += slider_h + SPACE_SM;

    let mut scroll_in = app.scroll_audio_in;
    paint_device_list(
        app,
        ui,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, sources_h)),
        row_h,
        label_h,
        &mut scroll_in,
        "audio-sources",
        &audio,
        false,
    );
    app.scroll_audio_in = scroll_in;
    y += sources_h;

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

mod controls;
use controls::*;
