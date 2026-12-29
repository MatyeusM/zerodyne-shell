//! Wifi list (`WifiList.qml` + `WifiRow.qml`): rows with signal
//! icon, SSID, secured-lock and forget actions, and the password
//! prompt sub-row (field + Join/Cancel) attached under its network.
//! Custom variable-height list (the generic fixed-row viewport
//! cannot express the prompt block), same AutoScrollbar thumb.

use egui::{Id, Painter, Rect, Sense, Ui, pos2, vec2};

use crate::icons;
use crate::shapes;
use crate::shell::ShellApp;
use crate::shell::model::WifiNetwork;
use crate::shell::widgets::{icon, text_center, text_field, text_field_id, text_left};
use crate::shell::worker::ExecTag;
use crate::theme::{FONT_BODY, ICON_ACTION, SPACE_SM, SPACE_XS, text};

const PROMPT_H: f32 = 40.0;
const PROMPT_GAP: f32 = 4.0;

fn main_row_h(painter: &Painter) -> f32 {
    (painter
        .layout_no_wrap("Ag".to_string(), text(FONT_BODY), egui::Color32::WHITE)
        .size()
        .y
        + SPACE_XS)
        .max(crate::theme::ROW_SINGLE)
}

pub fn content_height(app: &ShellApp, painter: &Painter) -> f32 {
    let main_h = main_row_h(painter);
    let mut total = 0.0;
    for net in &app.wifi_networks {
        total += main_h;
        if app.network_prompt_for.as_deref() == Some(net.ssid.as_str()) {
            total += PROMPT_GAP + PROMPT_H;
        }
    }
    total
}

pub fn paint(app: &mut ShellApp, ui: &mut Ui, rect: Rect) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let networks = app.wifi_networks.clone();
    let main_h = main_row_h(&painter);
    let total_h = content_height(app, &painter);
    let overflow = total_h > rect.height();
    let gutter = if overflow { 10.0 } else { 0.0 };
    let max_scroll = (total_h - rect.height()).max(0.0);
    app.scroll_wifi = app.scroll_wifi.clamp(0.0, max_scroll);

    let _viewport_resp = ui.interact(rect, Id::unique("wifi-list"), Sense::click());
    let pointer_in = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| rect.contains(pos));
    if pointer_in {
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if wheel != 0.0 {
            app.scroll_wifi = (app.scroll_wifi - wheel).clamp(0.0, max_scroll);
        }
    }

    let clip = painter.with_clip_rect(rect);
    let mut y = rect.min.y - app.scroll_wifi;
    for net in &networks {
        let prompt_open = app.network_prompt_for.as_deref() == Some(net.ssid.as_str());
        let _block_h = main_h
            + if prompt_open {
                PROMPT_GAP + PROMPT_H
            } else {
                0.0
            };
        let row_rect = Rect::from_min_size(
            pos2(rect.min.x, y),
            vec2((rect.width() - gutter).max(0.0), main_h),
        );
        let visible = row_rect.intersects(rect);
        if visible {
            paint_row(app, ui, &clip, row_rect, net);
        }
        y += main_h;
        if prompt_open && visible {
            paint_prompt(
                app,
                ui,
                &clip,
                Rect::from_min_size(
                    pos2(rect.min.x, y + PROMPT_GAP),
                    vec2(rect.width() - gutter, PROMPT_H),
                ),
            );
        }
        y += if prompt_open {
            PROMPT_GAP + PROMPT_H
        } else {
            0.0
        };
    }

    if overflow {
        let thumb_h = (rect.height() * rect.height() / total_h).clamp(24.0, rect.height());
        let thumb_y = rect.min.y + (app.scroll_wifi / total_h) * rect.height();
        shapes::fill_rect(
            &painter,
            Rect::from_min_size(pos2(rect.max.x - 2.0, thumb_y), vec2(2.0, thumb_h)),
            palette.text,
        );
    }
}

fn paint_row(app: &mut ShellApp, ui: &mut Ui, painter: &Painter, rect: Rect, net: &WifiNetwork) {
    let palette = app.tokens.palette;
    let cy = rect.center().y;
    let secured = net.security != "open";

    // Main row interact first; trailing action interacts after win
    // clicks in their own rects (egui topmost-wins).
    let row_resp = if !net.in_use {
        Some(
            ui.interact(
                rect,
                Id::unique(("wifi-row", net.ssid.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand),
        )
    } else {
        None
    };
    let hovered = row_resp.as_ref().is_some_and(|r| r.hovered());
    let main_color = if net.in_use || hovered {
        palette.primary
    } else {
        palette.text
    };

    // Trailing cursor: lock (secured), then forget (known, not in use).
    let mut cursor = rect.max.x - SPACE_SM;
    let mut lock_cx: Option<f32> = None;
    if secured {
        lock_cx = Some(cursor - ICON_ACTION / 2.0);
        cursor -= ICON_ACTION + SPACE_XS;
    }
    let mut forget_resp: Option<egui::Response> = None;
    let mut forget_cx: Option<f32> = None;
    if net.known && !net.in_use {
        forget_cx = Some(cursor - ICON_ACTION / 2.0);
        cursor -= ICON_ACTION + SPACE_XS;
        let frect = Rect::from_center_size(pos2(forget_cx.unwrap(), cy), vec2(24.0, 24.0));
        forget_resp = Some(
            ui.interact(
                frect,
                Id::unique(("wifi-forget", net.ssid.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand),
        );
    }

    icon(
        app,
        painter,
        icons::link_icon("wifi", net.signal as f32),
        pos2(rect.min.x + ICON_ACTION / 2.0, cy),
        ICON_ACTION,
        main_color,
    );
    let font = text(FONT_BODY);
    let label_x = rect.min.x + ICON_ACTION + SPACE_XS;
    let avail = (cursor - label_x).max(0.0);
    let label = shapes::elide_right(painter, &net.ssid, &font, avail);
    text_left(painter, label_x, cy, &label, &font, main_color);

    if let Some(cx) = lock_cx {
        icon(
            app,
            painter,
            icons::LOCK,
            pos2(cx, cy),
            ICON_ACTION,
            palette.muted,
        );
    }
    if let Some(cx) = forget_cx {
        let color = if forget_resp.as_ref().is_some_and(|r| r.hovered()) {
            palette.primary
        } else {
            palette.muted
        };
        icon(
            app,
            painter,
            icons::FORGET,
            pos2(cx, cy),
            ICON_ACTION,
            color,
        );
        if forget_resp.as_ref().is_some_and(|r| r.clicked())
            && app.request_exec(
                ExecTag::NetworkForget {
                    ssid: net.ssid.clone(),
                },
                "wifi-forget",
                std::slice::from_ref(&net.ssid),
            )
        {
            app.network_busy = true;
        }
    }

    if let Some(resp) = &row_resp {
        let _ = resp;
        if resp.clicked() {
            activate_row(app, net);
        }
    }
}

fn activate_row(app: &mut ShellApp, net: &WifiNetwork) {
    if net.in_use {
        return;
    }
    let needs_prompt = net.security != "open"
        && !net.known
        && app.network_prompt_for.as_deref() != Some(net.ssid.as_str());
    if needs_prompt {
        app.network_prompt_for = Some(net.ssid.clone());
        app.network_prompt_text.clear();
        return;
    }
    if app.request_exec(
        ExecTag::NetworkConnect {
            ssid: net.ssid.clone(),
        },
        "wifi-connect",
        std::slice::from_ref(&net.ssid),
    ) {
        app.network_busy = true;
    }
}

fn paint_prompt(app: &mut ShellApp, ui: &mut Ui, painter: &Painter, rect: Rect) {
    let palette = app.tokens.palette;
    let ssid = app.network_prompt_for.clone().unwrap_or_default();
    // Keep the field focused while the prompt is open (matches the
    // QML field grabbing focus when the prompt appears).
    ui.ctx().memory_mut(|memory| {
        memory.request_focus(text_field_id("wifi-prompt"));
    });
    let field_rect = Rect::from_min_size(rect.min, vec2(160.0, rect.height()));
    text_field(
        ui,
        field_rect,
        &mut app.network_prompt_text,
        "Password",
        true,
        false,
        palette,
        "wifi-prompt",
        true,
        true,
    );

    let font = text(FONT_BODY);
    let join_w = shapes::text_width(painter, "Join", &font) + 2.0 * SPACE_SM;
    let join_rect = Rect::from_min_size(
        pos2(field_rect.max.x + SPACE_XS, rect.min.y),
        vec2(join_w, rect.height()),
    );
    let disabled = app.network_busy;
    let join_resp = ui
        .interact(join_rect, Id::unique("wifi-join"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if disabled || join_resp.hovered() {
        palette.surface
    } else {
        palette.alt_surface
    };
    shapes::fill_rect(painter, join_rect, fill);
    text_center(
        painter,
        join_rect,
        "Join",
        &font,
        if disabled {
            palette.muted
        } else {
            palette.text
        },
    );
    if join_resp.clicked() && !disabled {
        let mut args = vec![ssid.clone()];
        if !app.network_prompt_text.is_empty() {
            args.push(app.network_prompt_text.clone());
        }
        if app.request_exec(ExecTag::NetworkConnect { ssid }, "wifi-connect", &args) {
            app.network_busy = true;
        }
    }

    let cancel_w = shapes::text_width(painter, "Cancel", &font) + 2.0 * SPACE_XS;
    let cancel_rect = Rect::from_min_size(
        pos2(join_rect.max.x + SPACE_XS, rect.min.y),
        vec2(cancel_w, rect.height()),
    );
    let cancel_resp = ui
        .interact(cancel_rect, Id::unique("wifi-cancel"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let cancel_color = if cancel_resp.hovered() {
        palette.primary
    } else {
        palette.muted
    };
    text_center(painter, cancel_rect, "Cancel", &font, cancel_color);
    if cancel_resp.clicked() {
        app.network_prompt_text.clear();
        app.network_prompt_for = None;
    }
}
