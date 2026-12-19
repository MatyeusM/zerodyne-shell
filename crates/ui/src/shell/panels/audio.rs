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
use crate::theme::{FONT_BASE, FONT_SM, SPACE_MD, SPACE_SM, SPACE_XS, mono, text, text_regular};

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
    let header_font = text(FONT_BASE);
    let header_h = painter
        .layout_no_wrap("Ag".to_string(), header_font.clone(), palette.text)
        .size()
        .y;
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), text(FONT_SM), palette.text)
        .size()
        .y;
    let row_h = label_h + SPACE_XS;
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
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_SM)))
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
    let pct_font = mono(FONT_BASE);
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
            &text(FONT_SM),
            palette.tertiary,
        );
    }
}

fn paint_slider(
    app: &mut ShellApp,
    ui: &mut Ui,
    rect: Rect,
    value_pct: f32,
    audible: bool,
    is_output: bool,
) {
    let palette = app.tokens.palette;
    let opacity = if audible { 1.0 } else { 0.5 };
    let outcome = slider(
        ui,
        rect,
        value_pct,
        opacity,
        palette,
        if is_output { "audio-out" } else { "audio-in" },
    );
    if outcome.right_clicked {
        if is_output {
            app.request_exec(
                ExecTag::AudioPanel,
                "audio-volume",
                &["mute-toggle".to_string()],
            );
        } else {
            app.request_exec(
                ExecTag::AudioPanel,
                "audio-input-mute",
                &["toggle".to_string()],
            );
        }
        return;
    }
    if let Some(live) = outcome.live_value {
        let delta = live.round() as i32 - value_pct.round() as i32;
        if delta != 0 {
            let arg = format!("{delta:+}");
            if is_output {
                app.request_exec(ExecTag::AudioPanel, "audio-volume", &[arg]);
            } else {
                app.request_exec(ExecTag::AudioPanel, "audio-input-mute", &[arg]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_device_list(
    app: &mut ShellApp,
    ui: &mut Ui,
    rect: Rect,
    row_h: f32,
    _label_h: f32,
    scroll: &mut f32,
    salt: &str,
    audio: &AudioView,
    is_output: bool,
) {
    let palette = app.tokens.palette;
    let painter = ui.painter().clone();
    let (empty_text, count) = if is_output {
        ("No outputs found", audio.sinks.len())
    } else {
        ("No inputs found", audio.sources.len())
    };
    if count == 0 {
        text_left(
            &painter,
            rect.min.x,
            rect.center().y,
            empty_text,
            &text(FONT_SM),
            palette.muted,
        );
        return;
    }
    let content_h = count as f32 * row_h;
    list_viewport(
        ui,
        rect,
        scroll,
        content_h,
        row_h,
        salt,
        |ui, painter, row_rect, i| {
            let (name, icon_name, is_default, index) = if is_output {
                let sink = &audio.sinks[i];
                (
                    sink.description.clone(),
                    icons::audio_device_icon(&sink.class, sink.volume_pct as f32, sink.muted),
                    sink.is_default,
                    sink.index,
                )
            } else {
                let source = &audio.sources[i];
                (
                    source.description.clone(),
                    icons::audio_source_device_icon(&source.class),
                    source.is_default,
                    source.index,
                )
            };
            let resp = ui
                .interact(row_rect, Id::unique((salt, i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hovered = resp.hovered();
            let color = if hovered {
                palette.secondary
            } else {
                palette.text
            };
            let cy = row_rect.center().y;
            icon(
                app,
                painter,
                icon_name,
                pos2(row_rect.min.x + SPACE_SM + 10.0, cy),
                20.0,
                color,
            );
            let font = if is_default {
                text(FONT_SM)
            } else {
                text_regular(FONT_SM)
            };
            let label_x = row_rect.min.x + SPACE_SM + 20.0 + SPACE_XS;
            let label = crate::shapes::elide_right(
                painter,
                &name,
                &font,
                (row_rect.max.x - SPACE_SM - label_x).max(0.0),
            );
            text_left(painter, label_x, cy, &label, &font, color);
            if resp.clicked() {
                if is_output {
                    app.request_exec(
                        ExecTag::AudioPanel,
                        "audio-output-default",
                        &[index.to_string(), audio.sinks[i].name.clone()],
                    );
                } else {
                    app.request_exec(
                        ExecTag::AudioPanel,
                        "audio-input-default",
                        &[index.to_string(), audio.sources[i].name.clone()],
                    );
                }
            }
        },
    );
}
