use super::*;

pub(super) fn paint_slider(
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
pub(super) fn paint_device_list(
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
            &text(FONT_BODY),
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
                palette.primary
            } else {
                palette.text
            };
            let cy = row_rect.center().y;
            icon(
                app,
                painter,
                icon_name,
                pos2(row_rect.min.x + SPACE_SM + ICON_DEVICE / 2.0, cy),
                ICON_DEVICE,
                color,
            );
            let font = if is_default {
                text(FONT_BODY)
            } else {
                text_medium(FONT_BODY)
            };
            let label_x = row_rect.min.x + SPACE_SM + ICON_DEVICE + SPACE_XS;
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
