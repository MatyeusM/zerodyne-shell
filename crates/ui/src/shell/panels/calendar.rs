//! Calendar card (`CalendarWindow.qml`): centred at the top, TL+BR
//! chamfer, month title, narrow weekday header (Sunday-first, en
//! locale), 42-cell grid with today highlighted. Read-only.

use egui::{Rect, Ui, pos2, vec2};
use zerodyne_core::clock;

use super::{CARD_BORDER, CHAMFER, PANEL_TOP, card_frame, inner};
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::text_center;
use crate::theme::{FONT_BODY, FONT_DETAIL, FONT_HEADING, SPACE_MD, SPACE_SM, text, text_medium};

const CELL: f32 = 32.0;
const CELL_GAP: f32 = 4.0;
const COLS: usize = 7;
const CELLS: usize = 42;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.calendar_open {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let now = clock::now();
    let grid_w = COLS as f32 * CELL + (COLS - 1) as f32 * CELL_GAP;
    let card_w = grid_w + 2.0 * SPACE_MD;
    let title_font = text(FONT_HEADING);
    let title = format!(
        "{} {}",
        clock::MONTH_NAMES[(now.month - 1) as usize],
        now.year
    );
    let title_h = painter
        .layout_no_wrap(title.clone(), title_font.clone(), palette.text)
        .size()
        .y;
    let header_font = text_medium(FONT_DETAIL);
    let header_h = painter
        .layout_no_wrap("S".to_string(), header_font.clone(), palette.text)
        .size()
        .y;
    let rows = CELLS / COLS;
    let grid_h = rows as f32 * CELL + (rows - 1) as f32 * CELL_GAP;
    let content_h = title_h + SPACE_SM + header_h + SPACE_SM + grid_h;
    let card_h = content_h + 2.0 * SPACE_MD;
    let x = ((screen.width() - card_w) / 2.0).max(0.0) + screen.min.x;
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let _ = CARD_BORDER;
    let _ = CHAMFER;
    let content = inner(rect, SPACE_MD);
    let mut y = content.min.y;
    text_center(
        &painter,
        Rect::from_min_size(content.min, vec2(content.width(), title_h)),
        &title,
        &title_font,
        palette.text,
    );
    y += title_h + SPACE_SM;

    // Weekday header, Sunday-first (Qt en locale).
    for col in 0..COLS {
        let cell_rect = Rect::from_min_size(
            pos2(content.min.x + col as f32 * (CELL + CELL_GAP), y),
            vec2(CELL, header_h),
        );
        text_center(
            &painter,
            cell_rect,
            clock::WEEKDAY_NAMES_NARROW[col],
            &header_font,
            palette.muted,
        );
    }
    y += header_h + SPACE_SM;

    let first_weekday = clock::weekday_of(now.year, now.month, 1) as usize;
    let dim = clock::days_in_month(now.year, now.month);
    let day_font = text(FONT_BODY);
    for index in 0..CELLS {
        let col = index % COLS;
        let row = index / COLS;
        let cell_rect = Rect::from_min_size(
            pos2(
                content.min.x + col as f32 * (CELL + CELL_GAP),
                y + row as f32 * (CELL + CELL_GAP),
            ),
            vec2(CELL, CELL),
        );
        if index < first_weekday {
            continue;
        }
        let day = (index - first_weekday + 1) as u32;
        if day > dim {
            continue;
        }
        if day == now.day {
            crate::shapes::fill_rect(&painter, cell_rect, palette.primary);
            text_center(
                &painter,
                cell_rect,
                &day.to_string(),
                &day_font,
                palette.background,
            );
        } else {
            text_center(
                &painter,
                cell_rect,
                &day.to_string(),
                &day_font,
                palette.text,
            );
        }
    }
}
