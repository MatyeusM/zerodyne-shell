//! Small painting helpers shared by bar/panel views: text placement,
//! separators, the audio slider (QML `AudioSlider`), and windowed
//! lists with the QML `AutoScrollbar` 2px thumb + 10px gutter.

use egui::text::LayoutJob;
use egui::{Align2, Color32, FontId, Id, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::ShellApp;
use crate::shapes;
use crate::theme::{FONT_SM, SPACE_XS, mono, text};

pub fn icon(
    app: &mut ShellApp,
    painter: &Painter,
    name: &str,
    center: Pos2,
    size: f32,
    tint: Color32,
) {
    // QML's Icon primitive normalised ink to 72% of the box; MDI
    // paths fill their grid more fully, so paint at 0.75x nominal
    // (measured against the QML power-menu screenshots).
    app.icons
        .paint(painter, painter.ctx(), name, center, size, tint);
}

pub fn text_left(
    painter: &Painter,
    x: f32,
    y_center: f32,
    text: &str,
    font: &FontId,
    color: Color32,
) {
    painter.text(
        pos2(x, y_center),
        Align2::LEFT_CENTER,
        text,
        font.clone(),
        color,
    );
}

pub fn text_right(
    painter: &Painter,
    x: f32,
    y_center: f32,
    text: &str,
    font: &FontId,
    color: Color32,
) {
    painter.text(
        pos2(x, y_center),
        Align2::RIGHT_CENTER,
        text,
        font.clone(),
        color,
    );
}

pub fn text_center(painter: &Painter, rect: Rect, text: &str, font: &FontId, color: Color32) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font.clone(),
        color,
    );
}

/// 1px horizontal rule (`components/Separator.qml`, Theme.muted).
pub fn separator(painter: &Painter, rect: Rect, color: Color32) {
    if rect.width() <= 0.0 {
        return;
    }
    let y = rect.center().y;
    painter.line_segment(
        [pos2(rect.min.x, y), pos2(rect.max.x, y)],
        Stroke::new(1.0, color),
    );
}

/// Wrapped multi-line text; returns the consumed height.
pub fn paint_wrapped(
    painter: &Painter,
    top_left: Pos2,
    width: f32,
    text: &str,
    font: &FontId,
    color: Color32,
) -> f32 {
    if width <= 0.0 || text.is_empty() {
        return 0.0;
    }
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font.clone(),
            color,
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    let height = galley.size().y;
    painter.galley(top_left, galley, color);
    height
}

pub fn wrapped_height(painter: &Painter, width: f32, text: &str, font: &FontId) -> f32 {
    if width <= 0.0 || text.is_empty() {
        return 0.0;
    }
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font.clone(),
            color: Color32::WHITE,
            ..Default::default()
        },
    );
    painter.layout_job(job).size().y
}

/// Section label: Rajdhani 14, caller supplies the muted colour.
pub fn section_label(painter: &Painter, x: f32, y_center: f32, label: &str, color: Color32) {
    text_left(painter, x, y_center, label, &text(FONT_SM), color);
}

/// Outcome of one `AudioSlider` frame.
#[derive(Debug, Default)]
pub struct SliderOutcome {
    /// Snapped live value while dragging (0..=100 step 5).
    pub live_value: Option<f32>,
    pub right_clicked: bool,
}

/// QML `AudioSlider`: 16px tall, 4px muted track, text-coloured fill
/// and 12px knob, value snapped to steps of 5. `opacity` scales all
/// paints (muted sliders render at half opacity in QML).
pub fn slider(
    ui: &mut Ui,
    rect: Rect,
    value_pct: f32,
    opacity: f32,
    palette: crate::theme::Palette,
    id_salt: &str,
) -> SliderOutcome {
    let painter = ui.painter().clone();
    let response = ui.interact(
        rect,
        Id::unique(("audio-slider", id_salt)),
        Sense::click_and_drag(),
    );
    let mut outcome = SliderOutcome {
        live_value: None,
        right_clicked: response.clicked_by(egui::PointerButton::Secondary),
    };

    let mut display = value_pct.clamp(0.0, 100.0);
    if response.is_pointer_button_down_on()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let frac = ((pos.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
        let snapped = (frac * 100.0 / 5.0).round() * 5.0;
        display = snapped.clamp(0.0, 100.0);
        outcome.live_value = Some(display);
    }

    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    let alpha = |c: Color32| crate::color::with_alpha(c, opacity * (c.a() as f32 / 255.0));
    shapes::fill_rect(&painter, track, alpha(palette.muted));
    let fill_w = rect.width() * display / 100.0;
    if fill_w > 0.0 {
        shapes::fill_rect(
            &painter,
            Rect::from_min_size(track.min, vec2(fill_w, 4.0)),
            alpha(palette.text),
        );
    }
    let knob_x = rect.min.x + fill_w;
    painter.circle_filled(pos2(knob_x, rect.center().y), 6.0, alpha(palette.text));
    if response.hovered() || response.is_pointer_button_down_on() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    outcome
}

/// Windowed list viewport (QML `ListView` + `AutoScrollbar`):
/// paints rows via `paint_row(painter, row_rect, index)` for the
/// visible window under a clip, scrolls by wheel over the rect, and
/// paints the 2px text thumb when overflowing (reserving the 10px
/// gutter beside rows, as QML does).
pub fn list_viewport(
    ui: &mut Ui,
    rect: Rect,
    scroll: &mut f32,
    content_height: f32,
    row_height: f32,
    id_salt: &str,
    mut paint_row: impl FnMut(&mut Ui, &Painter, Rect, usize),
) {
    if rect.height() <= 0.0 || row_height <= 0.0 {
        return;
    }
    let overflow = content_height > rect.height();
    let gutter = if overflow { 2.0 + SPACE_XS } else { 0.0 };
    let max_offset = (content_height - rect.height()).max(0.0);
    *scroll = scroll.clamp(0.0, max_offset);

    let response = ui.interact(rect, Id::unique(("list-viewport", id_salt)), Sense::click());
    let pointer_in = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| rect.contains(pos));
    if pointer_in {
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if wheel != 0.0 {
            *scroll = (*scroll - wheel).clamp(0.0, max_offset);
        }
    }

    let painter = ui.painter().clone().with_clip_rect(rect);
    let row_width = (rect.width() - gutter).max(0.0);
    let first = (*scroll / row_height).floor() as usize;
    let visible = (rect.height() / row_height).ceil() as usize + 2;
    let row_count = (content_height / row_height).ceil() as usize;
    for i in first..(first + visible).min(row_count) {
        let y = rect.min.y + i as f32 * row_height - *scroll;
        let row_rect = Rect::from_min_size(pos2(rect.min.x, y), vec2(row_width, row_height));
        paint_row(ui, &painter, row_rect, i);
    }

    if overflow {
        let thumb_h = (rect.height() * rect.height() / content_height).clamp(24.0, rect.height());
        let thumb_y = rect.min.y + (*scroll / content_height) * rect.height();
        shapes::fill_rect(
            ui.painter(),
            Rect::from_min_size(pos2(rect.max.x - 2.0, thumb_y), Vec2::new(2.0, thumb_h)),
            ui.visuals().strong_text_color(),
        );
    }
    let _ = response;
}

/// Outcome of one `text_field` frame.
#[derive(Debug, Default)]
pub struct TextFieldOutcome {
    pub changed: bool,
    pub accepted: bool,
}

/// QML `TextField` via the Aperture recipe: a borderless egui
/// `TextEdit` hosted in a centred-line child Ui, manual fill behind
/// it (altSurface, hover surface), mono 14 text, muted placeholder,
/// primary selection (from `Tokens::apply` visuals). Password mode
/// uses egui's `•` echo (QML used `●`; egui's is fixed).
#[allow(clippy::too_many_arguments)]
pub fn text_field(
    ui: &mut Ui,
    rect: Rect,
    value: &mut String,
    placeholder: &str,
    password: bool,
    align_center: bool,
    palette: crate::theme::Palette,
    id_salt: &str,
    enabled: bool,
    visible: bool,
) -> TextFieldOutcome {
    let painter = ui.painter().clone();
    let response_area = ui.interact(rect, Id::unique(("textfield-hit", id_salt)), Sense::click());
    if visible {
        let fill = if response_area.hovered() {
            palette.surface
        } else {
            palette.alt_surface
        };
        shapes::fill_rect(&painter, rect, fill);
    }

    // Host the TextEdit in a vertically centred line rect (the
    // Aperture `centered_line_rect` trick) so text sits mid-field.
    let font = mono(FONT_SM);
    let line_h = painter
        .layout_no_wrap("Ag".to_string(), font.clone(), Color32::WHITE)
        .size()
        .y;
    let line_rect = Rect::from_center_size(rect.center(), vec2(rect.width() - 8.0, line_h));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(line_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let text_color = if visible {
        palette.text
    } else {
        Color32::TRANSPARENT
    };
    let hint: egui::WidgetText = if visible {
        placeholder.into()
    } else {
        egui::RichText::new(placeholder)
            .color(Color32::TRANSPARENT)
            .into()
    };
    let mut edit = egui::TextEdit::singleline(value)
        .id(Id::unique(("textfield", id_salt)))
        .font(font)
        .text_color(text_color)
        .hint_text(hint)
        .frame(egui::Frame::NONE)
        .desired_width(line_rect.width());
    if password {
        edit = edit.password(true);
    }
    if align_center {
        edit = edit.align(egui::Align2::CENTER_CENTER);
    }
    if !enabled {
        // Disabled field (QML `enabled=false`): no widget, no focus.
        return TextFieldOutcome::default();
    }
    let resp = child.add(edit);
    let accepted = (resp.has_focus() || resp.lost_focus())
        && ui.input(|input| input.key_pressed(egui::Key::Enter));
    TextFieldOutcome {
        changed: resp.changed(),
        accepted,
    }
}

/// Height of one Rajdhani 14 label line (rows are label + padding).
pub fn label_height(painter: &Painter) -> f32 {
    painter
        .layout_no_wrap("Ag".to_string(), text(FONT_SM), Color32::WHITE)
        .size()
        .y
}

/// The egui id `text_field` uses for its TextEdit (for force-focus).
pub fn text_field_id(id_salt: &str) -> Id {
    Id::unique(("textfield", id_salt))
}

/// Rasterize an SVG (colours preserved) to an egui texture at `px`.
pub fn rasterize_svg(
    ctx: &egui::Context,
    svg: &str,
    px: u32,
    name: &str,
) -> Option<egui::TextureHandle> {
    let tree = resvg::usvg::Tree::from_str(
        svg,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .ok()?;
    let svg_size = tree.size();
    let (sx, sy) = (px as f32 / svg_size.width(), px as f32 / svg_size.height());
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia is premultiplied; egui wants unmultiplied RGBA.
    let mut pixels = vec![0u8; (px * px * 4) as usize];
    let src = pixmap.data();
    for i in 0..(px * px) as usize {
        let a = src[i * 4 + 3] as u32;
        if a == 0 {
            continue;
        }
        for ch in 0..3 {
            let premultiplied = src[i * 4 + ch] as u32;
            pixels[i * 4 + ch] = ((premultiplied * 255) / a).min(255) as u8;
        }
        pixels[i * 4 + 3] = a as u8;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &pixels);
    Some(ctx.load_texture(name, image, smooth_options()))
}

/// Linear-filtered texture options for loaded images (tray pixmaps,
/// app icons, wallpaper): egui's default nearest filtering makes
/// downscaled pixmaps look pixelated next to QML's smooth scaling.
pub fn smooth_options() -> egui::TextureOptions {
    egui::TextureOptions {
        magnification: egui::TextureFilter::Linear,
        minification: egui::TextureFilter::Linear,
        // Mipmaps matter most for downscaling big pixmaps (voxtype
        // 128px -> 20px tray cell): linear taps alone still alias.
        mipmap_mode: Some(egui::TextureFilter::Linear),
        ..Default::default()
    }
}

#[cfg(test)]
mod lock_probe_tests {
    use super::*;

    /// Replicates the lock paint pattern across two viewports
    /// (main + dark) sharing one password buffer and field id:
    /// keyboard events delivered only to the dark viewport must
    /// still type and submit.
    #[test]
    fn dark_surface_typing_reaches_shared_buffer() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Tokens::shell(true).palette;
        let mut value = String::new();
        let rect = Rect::from_min_size(pos2(100.0, 100.0), vec2(320.0, 44.0));
        let vp_dark = egui::ViewportId::from_hash_of("lock-dark");

        let paint = |ctx: &egui::Context,
                     vp: egui::ViewportId,
                     events: Vec<egui::Event>,
                     value: &mut String|
         -> bool {
            let input = egui::RawInput {
                viewport_id: vp,
                viewports: std::iter::once((vp, egui::ViewportInfo::default())).collect(),
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0))),
                events,
                focused: true,
                time: Some(1.0),
                ..Default::default()
            };
            let mut accepted = false;
            let mut out = ctx.run_ui(input, |ui| {
                ui.ctx().memory_mut(|memory| {
                    memory.request_focus(text_field_id("lock-password"));
                });
                let outcome = text_field(
                    ui,
                    rect,
                    value,
                    "Password",
                    true,
                    true,
                    palette,
                    "lock-password",
                    true,
                    true,
                );
                accepted = outcome.accepted;
            });
            out.textures_delta.clear();
            accepted
        };

        // Frame 1: both surfaces paint (focus requested in each).
        paint(&ctx, egui::ViewportId::ROOT, vec![], &mut value);
        paint(&ctx, vp_dark, vec![], &mut value);
        // Frame 2: typing lands on the dark surface only.
        paint(&ctx, egui::ViewportId::ROOT, vec![], &mut value);
        paint(
            &ctx,
            vp_dark,
            vec![egui::Event::Text("x".into()), egui::Event::Text("y".into())],
            &mut value,
        );
        assert_eq!(value, "xy", "dark-surface typing did not land");
        // Frame 3: Enter on the dark surface submits.
        paint(&ctx, egui::ViewportId::ROOT, vec![], &mut value);
        let accepted = paint(
            &ctx,
            vp_dark,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut value,
        );
        assert!(accepted, "dark-surface Enter did not submit");
    }
}
