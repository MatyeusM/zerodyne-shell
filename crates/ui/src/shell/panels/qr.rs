//! QR share panel (`QrPanel.qml`): centred card with the wifi
//! credentials matrix. The password line shows the PSK on screen
//! only — it is never logged anywhere.

use egui::{Color32, Rect, Ui, pos2, vec2};

use super::card_frame;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{paint_wrapped, wrapped_height};
use crate::theme::{FONT_BODY, FONT_HEADING, SPACE_MD, SPACE_SM, text};

const PADDING: f32 = SPACE_MD;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_qr {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let font = text(FONT_BODY);
    let heading = text(FONT_HEADING);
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
    let title_w = crate::shapes::text_width(&painter, &title, &heading);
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
    let password = qr.as_ref().map_or("", |q| q.password.as_str());
    let password_w = crate::shapes::text_width(&painter, password, &font);
    let inner_w = matrix_w.max(
        title_w
            .max(password_w)
            .clamp(208.0, 384.0)
            .min((screen.width() - 2.0 * PADDING).max(1.0)),
    );
    let card_w = inner_w + 2.0 * PADDING;
    let centered = |value: &str, face: egui::FontId, color| {
        let mut job = egui::text::LayoutJob::simple(value.to_owned(), face, color, inner_w);
        job.halign = egui::Align::Center;
        painter.layout_job(job)
    };
    let title = centered(&title, heading, palette.text);
    let password = (!password.is_empty()).then(|| centered(password, font.clone(), palette.muted));
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, card_w - 2.0 * PADDING, e, &font))
        .unwrap_or(0.0);
    let mut content_h = title.size().y;
    if qr.is_some() {
        content_h += SPACE_SM + matrix_w;
    }
    if let Some(line) = &password {
        content_h += SPACE_SM + line.size().y;
    }
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
    let card_h = content_h + 2.0 * PADDING;
    let rect = Rect::from_center_size(screen.center(), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let mut y = rect.min.y + PADDING;
    let title_h = title.size().y;
    painter.galley(pos2(rect.center().x, y), title, palette.text);
    y += title_h;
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
    if let Some(line) = password {
        y += SPACE_SM;
        let height = line.size().y;
        painter.galley(pos2(rect.center().x, y), line, palette.muted);
        y += height;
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
