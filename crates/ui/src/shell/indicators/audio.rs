use super::*;

const AUDIO_INSET: f32 = crate::theme::SPACE_MD;
const ICON_GAP: f32 = SPACE_SM / 2.0;

fn percentage_width(painter: &egui::Painter, font: &egui::FontId) -> f32 {
    // Reserve three wide digits so the mic hit target stays fixed during volume changes.
    shapes::text_width(painter, "888%", font).ceil()
}

/// Sum MouseWheel deltas (in notches) seen this frame by `ui`.
fn wheel_notches(ui: &Ui) -> f32 {
    ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::MouseWheel { delta, unit, .. } => Some(match unit {
                    egui::MouseWheelUnit::Line => -delta.y,
                    egui::MouseWheelUnit::Point => -delta.y / 40.0,
                    egui::MouseWheelUnit::Page => -delta.y,
                }),
                _ => None,
            })
            .sum()
    })
}

fn exec_audio_bar(app: &mut ShellApp, op: &str, arg: &str) {
    app.request_exec(
        crate::shell::worker::ExecTag::AudioBarAfterPoll,
        op,
        &[arg.to_string()],
    );
}

/// Audio segment (left of the clock, tucked under its BL chamfer).
pub fn paint_audio(app: &mut ShellApp, ui: &mut Ui, clock_rect: Rect, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let right_edge = clock_rect.min.x + CHAMFER_CUT;
    let segment = Rect::from_min_size(
        pos2(right_edge - BAR_INDICATOR_WIDTH, bar.min.y),
        vec2(BAR_INDICATOR_WIDTH, BAR_HEIGHT),
    );
    fill_panel(
        &ui.painter().clone(),
        segment,
        CornerCuts::BL,
        CHAMFER_CUT,
        palette.surface,
    );
    panel_border(
        &ui.painter().clone(),
        segment,
        CornerCuts::BL,
        CHAMFER_CUT,
        2.0,
        Sides::NO_TOP_RIGHT,
        palette.primary,
    );
    app.bar_rects.audio = segment;

    let painter = ui.painter().clone();
    let audio = app.audio.clone();
    let connected = audio.as_ref().is_some_and(|a| a.connected());
    let volume_pct = audio.as_ref().map(|a| a.volume_pct).unwrap_or(0);
    let out_muted = !connected || audio.as_ref().is_some_and(|a| a.muted);
    let sink_class = audio
        .as_ref()
        .map(|a| a.sink.class.as_str())
        .unwrap_or("other")
        .to_string();
    let sink_bt = audio.as_ref().is_some_and(|a| a.sink.bluetooth);
    let source_present = audio.as_ref().is_some_and(|a| a.source_present());
    let input_muted = !connected || audio.as_ref().is_none_or(|a| a.input_muted_qml());

    // Zones first (interacts under the painted content): the mic
    // zone starts at the painted mic glyph's box left edge (QML
    // sized its zone as rowRight + iconSize from the right edge,
    // which only aligns when the centred group fills the inner
    // width; deriving it from the actual layout keeps the glyph
    // fully clickable at any percentage width).
    let pct_text = if connected {
        format!("{volume_pct}%")
    } else {
        "--".to_string()
    };
    let pct_font = text(BAR_FONT_SIZE);
    let pct_w = percentage_width(&painter, &pct_font);
    let mut group_w = pct_w + ICON_GAP + ICON_SIZE + ICON_GAP + ICON_SIZE;
    if sink_bt {
        group_w += ICON_SIZE - 2.0; // badge overlaps the device glyph by 2px
    }
    let inner_x = segment.min.x + AUDIO_INSET;
    let inner_w = BAR_INDICATOR_WIDTH - 2.0 * AUDIO_INSET;
    let group_x = (inner_x + (inner_w - group_w) / 2.0).round();
    let mic_box_left = group_x
        + pct_w
        + ICON_GAP
        + ICON_SIZE
        + if sink_bt { ICON_SIZE - 2.0 } else { 0.0 }
        + ICON_GAP;
    let mic_zone = Rect::from_min_size(
        pos2(mic_box_left, segment.min.y),
        vec2(segment.max.x - mic_box_left, BAR_HEIGHT),
    );
    let out_zone = Rect::from_min_size(segment.min, vec2(mic_box_left - segment.min.x, BAR_HEIGHT));
    let out_resp = ui
        .interact(out_zone, egui::Id::unique("audio-out-zone"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mic_resp = ui
        .interact(mic_zone, egui::Id::unique("audio-mic-zone"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let out_hover = out_resp.hovered();
    let mic_hover = mic_resp.hovered();
    let (out_clicked, out_mid, out_right) = (
        out_resp.clicked_by(PointerButton::Primary),
        out_resp.clicked_by(PointerButton::Middle),
        out_resp.clicked_by(PointerButton::Secondary),
    );
    let (mic_primary, mic_mid, mic_secondary) = (
        mic_resp.clicked_by(PointerButton::Primary),
        mic_resp.clicked_by(PointerButton::Middle),
        mic_resp.clicked_by(PointerButton::Secondary),
    );

    // Wheel accumulators (120 units per notch, as in QML).
    if out_hover {
        app.wheel_acc_out += wheel_notches(ui) * 120.0;
        let steps = (app.wheel_acc_out / 120.0).trunc();
        if steps != 0.0 {
            app.wheel_acc_out -= steps * 120.0;
            exec_audio_bar(app, "audio-volume", &format!("{:+}", steps as i32 * 5));
        }
    }
    if mic_hover {
        app.wheel_acc_mic += wheel_notches(ui) * 120.0;
        let steps = (app.wheel_acc_mic / 120.0).trunc();
        if steps != 0.0 {
            app.wheel_acc_mic -= steps * 120.0;
            exec_audio_bar(app, "audio-input-mute", &format!("{:+}", steps as i32 * 5));
        }
    }

    if out_mid {
        exec_audio_bar(app, "audio-volume", "mute-toggle");
    }
    if out_right {
        exec_audio_bar(app, "audio-input-mute", "toggle");
    }
    if mic_primary || mic_secondary {
        exec_audio_bar(app, "audio-input-mute", "toggle");
    }
    if mic_mid {
        exec_audio_bar(app, "audio-volume", "mute-toggle");
    }
    if out_clicked {
        app.open_audio = !app.open_audio;
    }

    // Content: centred group inside 16px insets (layout computed
    // above for the click zones).
    let mut x = group_x;
    let cy = segment.center().y;

    let out_color = if out_muted {
        palette.muted
    } else if out_hover {
        palette.primary
    } else {
        palette.text
    };
    let pct_color = if out_muted { palette.muted } else { out_color };
    text_right(&painter, x + pct_w, cy, &pct_text, &pct_font, pct_color);
    x += pct_w + ICON_GAP;

    // out_muted already folds in "disconnected", matching the QML
    // audioDeviceGlyph(cls, pct, outMuted) call (mute short-circuits).
    let device_icon_name = icons::audio_device_icon(&sink_class, volume_pct as f32, out_muted);
    icon(
        app,
        &painter,
        device_icon_name,
        pos2(x + ICON_SIZE / 2.0, cy),
        ICON_SIZE,
        out_color,
    );
    x += ICON_SIZE;
    if sink_bt {
        x -= 2.0;
        icon(
            app,
            &painter,
            icons::BLUETOOTH,
            pos2(x + ICON_SIZE / 2.0, cy),
            ICON_SIZE,
            out_color,
        );
        x += ICON_SIZE;
    }
    x += ICON_GAP;
    let mic_color = if !source_present || input_muted {
        palette.muted
    } else if mic_hover {
        palette.primary
    } else {
        palette.text
    };
    let mic_icon = icons::audio_source_icon(input_muted);
    icon(
        app,
        &painter,
        mic_icon,
        pos2(x + ICON_SIZE / 2.0, cy),
        ICON_SIZE,
        mic_color,
    );
    segment
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rajdhani_percentages_fit_without_moving_the_mic() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            crate::fonts::install(&ctx);
            ctx.set_pixels_per_point(scale);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let font = text(BAR_FONT_SIZE);
                let width = |s: &str| shapes::text_width(ui.painter(), s, &font);
                let slot = percentage_width(ui.painter(), &font);
                for pct in 0..=150 {
                    assert!(width(&format!("{pct}%")) <= slot, "{pct}% at {scale}x");
                }
                let group = slot + ICON_GAP * 2.0 + ICON_SIZE * 3.0 - 2.0;
                assert!(group <= BAR_INDICATOR_WIDTH - 2.0 * AUDIO_INSET);
            });
            output.textures_delta.clear();
        }
    }
}
