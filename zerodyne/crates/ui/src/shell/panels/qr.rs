//! QR share panel (`QrPanel.qml`): centred card with the wifi
//! credentials matrix. The password line shows the PSK on screen
//! only — it is never logged anywhere.

use egui::{Color32, Rect, Ui, pos2, vec2};

use super::card_frame;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{paint_wrapped, text_center, wrapped_height};
use crate::theme::{FONT_SM, SPACE_MD, SPACE_SM, text};

const PADDING: f32 = SPACE_MD;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_qr {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let font = text(FONT_SM);
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), font.clone(), palette.text)
        .size()
        .y;
    let qr = app.qr.clone();
    let title = match &qr {
        Some(q) => q.ssid.clone(),
        None => {
            if app.qr_loading {
                "Loading…".to_string()
            } else {
                "Share Wi-Fi".to_string()
            }
        }
    };
    let title_w = crate::shapes::text_width(&painter, &title, &font);
    let size = qr
        .as_ref()
        .map(|q| if q.size > 0 { q.size } else { q.rows.len() })
        .unwrap_or(0);
    let module_px = if size > 0 {
        ((200.0 / size as f32).floor() as i32).max(3) as f32
    } else {
        4.0
    };
    let matrix_w = size as f32 * module_px;
    let error = app.qr_error.clone();
    // Loading width: roomy enough for the title + error text.
    let card_w = if qr.is_some() {
        matrix_w + 2.0 * PADDING
    } else {
        (title_w + 2.0 * PADDING).max(240.0)
    };
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, card_w - 2.0 * PADDING, e, &font))
        .unwrap_or(0.0);
    let show_password = qr.as_ref().is_some_and(|q| !q.password.is_empty());
    let mut content_h = label_h;
    if qr.is_some() {
        content_h += SPACE_SM + matrix_w;
    }
    if show_password {
        content_h += SPACE_SM + label_h;
    }
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
    let card_h = content_h + 2.0 * PADDING;
    let rect = Rect::from_center_size(screen.center(), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let mut y = rect.min.y + PADDING;
    text_center(
        &painter,
        Rect::from_min_size(pos2(rect.min.x, y), vec2(card_w, label_h)),
        &title,
        &font,
        palette.text,
    );
    y += label_h;

    if let Some(q) = &qr {
        y += SPACE_SM;
        let matrix_x = rect.min.x + (card_w - matrix_w) / 2.0;
        let white = Color32::WHITE;
        crate::shapes::fill_rect(
            &painter,
            Rect::from_min_size(pos2(matrix_x, y), vec2(matrix_w, matrix_w)),
            white,
        );
        for (row_index, row) in q.rows.iter().enumerate() {
            let ry = y + row_index as f32 * module_px;
            for (col_index, ch) in row.chars().enumerate() {
                if ch == '1' {
                    crate::shapes::fill_rect(
                        &painter,
                        Rect::from_min_size(
                            pos2(matrix_x + col_index as f32 * module_px, ry),
                            vec2(module_px, module_px),
                        ),
                        palette.background,
                    );
                }
            }
        }
        y += matrix_w;
    }
    if show_password {
        y += SPACE_SM;
        let password = qr.as_ref().expect("checked above").password.clone();
        text_center(
            &painter,
            Rect::from_min_size(pos2(rect.min.x, y), vec2(card_w, label_h)),
            &password,
            &font,
            palette.muted,
        );
        y += label_h;
    }
    if let Some(error) = &error {
        y += SPACE_SM;
        paint_wrapped(
            &painter,
            pos2(rect.min.x + PADDING, y),
            card_w - 2.0 * PADDING,
            error,
            &font,
            palette.tertiary,
        );
    }
}
