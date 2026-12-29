//! Network panel (`NetworkPanel.qml`): connection hero, link stats,
//! band selector, wifi list with password prompt. Card TL+BR
//! chamfer, right edge at the connectivity indicator.

pub mod list;

use egui::{Id, PointerButton, Rect, Sense, Ui, pos2, vec2};

use super::{PANEL_TOP, card_frame, inner};
use crate::icons;
use crate::shapes;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::model::{self, LinkView};
use crate::shell::widgets::{
    icon, paint_wrapped, section_label, separator, text_left, wrapped_height,
};
use crate::shell::worker::ExecTag;
use crate::theme::{
    FONT_BODY, FONT_DETAIL, FONT_HEADING, ICON_ACTION, ICON_HEADER, SPACE_MD, SPACE_SM, SPACE_XS,
    text, text_medium,
};

const PADDING: f32 = SPACE_MD;
const HERO_H: f32 = crate::theme::ROW_DOUBLE;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_network {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let link = app.link.clone();
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), text(FONT_BODY), palette.text)
        .size()
        .y;
    let small_h = painter
        .layout_no_wrap("Ag".to_string(), text_medium(FONT_DETAIL), palette.text)
        .size()
        .y;

    // Width: widest measured need (wifi rows / hero), floored/capped.
    let mut inner_w = 384.0f32;
    for net in &app.wifi_networks {
        let w = shapes::text_width(&painter, &net.ssid, &text(FONT_BODY))
            + 3.0 * (ICON_ACTION + SPACE_XS)
            + SPACE_SM;
        inner_w = inner_w.max(w);
    }
    if let Some(link) = &link {
        let hero_w = ICON_HEADER
            + SPACE_SM
            + shapes::text_width(&painter, &link.title(), &text(FONT_HEADING)).max(
                shapes::text_width(&painter, &link.subtitle(), &text_medium(FONT_DETAIL)),
            )
            + SPACE_SM
            + 52.0;
        inner_w = inner_w.max(hero_w);
    }
    inner_w = inner_w.clamp(384.0, 512.0);
    let card_w = inner_w + 2.0 * PADDING;

    let error = app.network_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_BODY)))
        .unwrap_or(0.0);
    let band = app.band.clone();
    let show_band = link.is_some() && band.is_some();
    let stats_h = if link.is_some() {
        label_h + SPACE_SM + 4.0 * small_h + 3.0 * 4.0
    } else {
        0.0
    };
    let wifi_content_h = list::content_height(app, &painter);
    let wifi_h = wifi_content_h.min(192.0);

    // Column of sections with 12px spacing (separators are children).
    let mut content_h = HERO_H;
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
    if link.is_some() {
        content_h += SPACE_SM + 1.0 + SPACE_SM + stats_h;
    }
    if show_band {
        content_h += SPACE_SM + 1.0 + SPACE_SM + label_h;
    }
    content_h += SPACE_SM + 1.0 + SPACE_SM + label_h + SPACE_SM + wifi_h;
    let card_h = content_h + 2.0 * PADDING;

    let anchor_right = app.bar_rects.connectivity.max.x;
    let x = (anchor_right - card_w).max(screen.min.x);
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let body = inner(rect, PADDING);
    let mut y = body.min.y;

    paint_hero(app, ui, &rect, body.min.x, y, inner_w);
    y += HERO_H;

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
        y += error_h;
    }
    if let Some(link) = &link {
        y += SPACE_SM;
        separator(
            &painter,
            Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
            palette.muted,
        );
        y += 1.0 + SPACE_SM;
        section_label(
            &painter,
            body.min.x,
            y + label_h / 2.0,
            "Statistics",
            palette.muted,
        );
        y += label_h + SPACE_SM;
        paint_stats(app, &painter, body.min.x, y, inner_w, link);
        y += stats_h - label_h - SPACE_SM;
    }
    if show_band {
        y += SPACE_SM;
        separator(
            &painter,
            Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
            palette.muted,
        );
        y += 1.0 + SPACE_SM;
        paint_band(
            app,
            ui,
            body.min.x,
            y,
            inner_w,
            label_h,
            band.as_ref().unwrap(),
        );
        y += label_h;
    }
    y += SPACE_SM;
    separator(
        &painter,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, 1.0)),
        palette.muted,
    );
    y += 1.0 + SPACE_SM;
    let header = if app.wifi_scanning {
        "Wi-Fi networks · scanning…"
    } else {
        "Wi-Fi networks"
    };
    section_label(
        &painter,
        body.min.x,
        y + label_h / 2.0,
        header,
        palette.muted,
    );
    y += label_h + SPACE_SM;
    list::paint(
        app,
        ui,
        Rect::from_min_size(pos2(body.min.x, y), vec2(inner_w, wifi_h)),
    );
}

mod details;
use details::*;
