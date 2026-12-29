use super::*;

/// Outcome of one `text_field` frame.
#[derive(Debug, Default)]
pub struct TextFieldOutcome {
    pub changed: bool,
    pub accepted: bool,
}

/// QML `TextField` via the Aperture recipe: a borderless egui
/// `TextEdit` hosted in a centred-line child Ui, manual fill behind
/// it (altSurface, hover surface), Rajdhani Bold 16 text, muted placeholder,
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
    let font = text(FONT_BODY);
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

/// Height of one Rajdhani 16 label line (rows are label + padding).
pub fn label_height(painter: &Painter) -> f32 {
    painter
        .layout_no_wrap("Ag".to_string(), text(FONT_BODY), Color32::WHITE)
        .size()
        .y
}

/// The egui id `text_field` uses for its TextEdit (for force-focus).
pub fn text_field_id(id_salt: &str) -> Id {
    Id::unique(("textfield", id_salt))
}
