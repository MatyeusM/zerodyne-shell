//! Bluetooth panel (`BluetoothPanel.qml`, `BluetoothDeviceList.qml`,
//! `BluetoothRow.qml`, `BluetoothHero.qml`): live BlueZ devices
//! grouped CONNECTED / PAIRED / AVAILABLE, with optimistic pending
//! labels reconciled by snapshots (see `poll.rs`).

use std::time::Instant;

use egui::{Id, Rect, Sense, Ui, pos2, vec2};

use super::{PANEL_TOP, card_frame, inner};
use crate::icons;
use crate::shell::BtPending;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{
    icon, paint_wrapped, section_label, separator, text_left, wrapped_height,
};
use crate::shell::worker::{ExecArea, ExecTag};
use crate::theme::{FONT_SM, FONT_XS, SPACE_MD, SPACE_SM, SPACE_XS, mono_regular, text};

const INNER_W: f32 = 300.0; // QML content floor
const PADDING: f32 = SPACE_MD;
const HERO_H: f32 = 32.0;
const LIST_MAX_H: f32 = 192.0;

#[derive(Debug, Clone)]
struct Proj {
    address: String,
    name: String,
    connected: bool,
    known: bool,
    detail: String,
    icon_name: String,
    pending: Option<BtPending>,
}

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_bluetooth {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), text(FONT_SM), palette.text)
        .size()
        .y;
    let title_h = label_h;
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), mono_regular(FONT_XS), palette.muted)
        .size()
        .y;

    let (connected, known, discovered) = project(app);
    let error = app.bt_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, INNER_W, e, &text(FONT_SM)))
        .unwrap_or(0.0);

    let row_h = |p: &Proj| -> f32 {
        let two_line = p.pending.is_some() || !p.detail.is_empty();
        let lines = if two_line { title_h + sub_h } else { title_h };
        lines.max(28.0) + SPACE_XS
    };
    let header_h = label_h + SPACE_XS;
    let mut scroll_content = 0.0f32;
    if !known.is_empty() {
        scroll_content += header_h;
    }
    for p in &known {
        scroll_content += row_h(p);
    }
    if !discovered.is_empty() {
        scroll_content += header_h;
    }
    for p in &discovered {
        scroll_content += row_h(p);
    }
    let connected_h = if connected.is_empty() {
        0.0
    } else {
        1.0 + SPACE_XS + label_h + SPACE_XS + connected.iter().map(&row_h).sum::<f32>()
    };
    let has_scroll_rows = !known.is_empty() || !discovered.is_empty();
    let show_mid_sep = !connected.is_empty() && has_scroll_rows;
    let list_h = if has_scroll_rows {
        scroll_content.min(LIST_MAX_H)
    } else {
        label_h
    };

    let mut content_h = HERO_H;
    if error.is_some() {
        content_h += SPACE_SM + error_h;
    }
    if !connected.is_empty() {
        content_h += SPACE_SM + connected_h;
    }
    if show_mid_sep {
        content_h += SPACE_SM + 1.0;
    }
    content_h += SPACE_SM + list_h;
    let card_h = content_h + 2.0 * PADDING;
    let card_w = INNER_W + 2.0 * PADDING;
    let x = (app.bar_rects.connectivity.max.x - card_w).max(screen.min.x);
    let rect = Rect::from_min_size(pos2(x, screen.min.y + PANEL_TOP), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let body = inner(rect, PADDING);
    let mut y = body.min.y;

    paint_hero(app, ui, body.min.x, y, INNER_W);
    y += HERO_H;

    if let Some(error) = &error {
        y += SPACE_SM;
        paint_wrapped(
            &painter,
            pos2(body.min.x, y),
            INNER_W,
            error,
            &text(FONT_SM),
            palette.tertiary,
        );
        y += error_h;
    }

    if !connected.is_empty() {
        y += SPACE_SM;
        separator(
            &painter,
            Rect::from_min_size(pos2(body.min.x, y), vec2(INNER_W, 1.0)),
            palette.muted,
        );
        y += 1.0 + SPACE_XS;
        section_label(
            &painter,
            body.min.x,
            y + label_h / 2.0,
            "CONNECTED",
            palette.muted,
        );
        y += label_h + SPACE_XS;
        for p in &connected {
            let h = row_h(p);
            paint_row(
                app,
                ui,
                Rect::from_min_size(pos2(body.min.x, y), vec2(INNER_W, h)),
                p,
            );
            y += h;
        }
    }
    if show_mid_sep {
        y += SPACE_SM;
        separator(
            &painter,
            Rect::from_min_size(pos2(body.min.x, y), vec2(INNER_W, 1.0)),
            palette.muted,
        );
        y += 1.0;
    }
    y += SPACE_SM;
    let list_rect = Rect::from_min_size(pos2(body.min.x, y), vec2(INNER_W, list_h));
    if has_scroll_rows {
        paint_scroll_list(app, ui, list_rect, &known, &discovered, header_h, &row_h);
    } else {
        let empty = if !app.bt_available {
            "No Bluetooth adapter"
        } else if !app.bt_powered {
            "Turn Bluetooth on to scan"
        } else if app.bt_discovering {
            "Scanning for devices…"
        } else {
            "No devices found"
        };
        text_left(
            &painter,
            body.min.x,
            list_rect.center().y,
            empty,
            &text(FONT_SM),
            palette.muted,
        );
    }
}

fn project(app: &ShellApp) -> (Vec<Proj>, Vec<Proj>, Vec<Proj>) {
    let mut connected: Vec<Proj> = Vec::new();
    let mut known: Vec<Proj> = Vec::new();
    let mut discovered: Vec<Proj> = Vec::new();
    for dev in &app.bt_devices {
        let name = dev.name.trim().to_string();
        if is_machine_name(&name, &dev.address) {
            continue;
        }
        let is_known = dev.paired || dev.bonded || dev.trusted;
        let detail = if dev.connected {
            dev.battery_pct
                .map(|pct| format!("{pct}%"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let proj = Proj {
            address: dev.address.clone(),
            name: if name.is_empty() {
                dev.address.clone()
            } else {
                name
            },
            connected: dev.connected,
            known: is_known,
            detail,
            icon_name: dev.icon.clone(),
            pending: app.bt_pending.get(&dev.address).map(|(status, _)| *status),
        };
        if dev.connected {
            connected.push(proj);
        } else if is_known {
            known.push(proj);
        } else {
            discovered.push(proj);
        }
    }
    let by_name = |a: &Proj, b: &Proj| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    connected.sort_by(by_name);
    known.sort_by(by_name);
    discovered.sort_by(by_name);
    (connected, known, discovered)
}

/// QML filter: drop devices whose name is empty or machine-like
/// (UUID forms, `0x…`, MAC-like) so the panel only shows human names.
pub fn is_machine_name(name: &str, address: &str) -> bool {
    let n = name.trim();
    if n.is_empty() || n.eq_ignore_ascii_case(address) {
        return true;
    }
    is_uuid_like(n) || is_mac_like(n)
}

fn is_uuid_like(n: &str) -> bool {
    if let Some(hex) = n.strip_prefix("0x")
        && !hex.is_empty()
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return true;
    }
    let parts: Vec<&str> = n.split('-').collect();
    if parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(parts.iter())
            .all(|(len, part)| part.len() == *len && part.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return true;
    }
    n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_mac_like(n: &str) -> bool {
    let parts: Vec<&str> = n.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn paint_scroll_list(
    app: &mut ShellApp,
    ui: &mut Ui,
    rect: Rect,
    known: &[Proj],
    discovered: &[Proj],
    header_h: f32,
    row_h: &dyn Fn(&Proj) -> f32,
) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let content_h = (if known.is_empty() { 0.0 } else { header_h })
        + known.iter().map(row_h).sum::<f32>()
        + (if discovered.is_empty() { 0.0 } else { header_h })
        + discovered.iter().map(row_h).sum::<f32>();
    let overflow = content_h > rect.height();
    let gutter = if overflow { 10.0 } else { 0.0 };
    let max_scroll = (content_h - rect.height()).max(0.0);
    app.scroll_bt = app.scroll_bt.clamp(0.0, max_scroll);

    let _resp = ui.interact(rect, Id::unique("bt-list"), Sense::click());
    let pointer_in = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| rect.contains(pos));
    if pointer_in {
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if wheel != 0.0 {
            app.scroll_bt = (app.scroll_bt - wheel).clamp(0.0, max_scroll);
        }
    }

    let clip = painter.with_clip_rect(rect);
    let row_w = (rect.width() - gutter).max(0.0);
    let mut y = rect.min.y - app.scroll_bt;
    let paint_section =
        |app: &mut ShellApp, ui: &mut Ui, y: &mut f32, header: Option<&str>, rows: &[Proj]| {
            if let Some(header) = header {
                if Rect::from_min_size(pos2(rect.min.x, *y), vec2(row_w, header_h)).intersects(rect)
                {
                    section_label(
                        &clip,
                        rect.min.x,
                        *y + header_h / 2.0,
                        header,
                        palette.muted,
                    );
                }
                *y += header_h;
            }
            for p in rows {
                let h = row_h(p);
                let row_rect = Rect::from_min_size(pos2(rect.min.x, *y), vec2(row_w, h));
                if row_rect.intersects(rect) {
                    paint_row(app, ui, row_rect, p);
                }
                *y += h;
            }
        };
    if !known.is_empty() {
        paint_section(app, ui, &mut y, Some("PAIRED"), known);
    }
    if !discovered.is_empty() {
        paint_section(app, ui, &mut y, Some("AVAILABLE"), discovered);
    }

    if overflow {
        let thumb_h = (rect.height() * rect.height() / content_h).clamp(24.0, rect.height());
        let thumb_y = rect.min.y + (app.scroll_bt / content_h) * rect.height();
        crate::shapes::fill_rect(
            &painter,
            Rect::from_min_size(pos2(rect.max.x - 2.0, thumb_y), vec2(2.0, thumb_h)),
            palette.text,
        );
    }
}

fn paint_row(app: &mut ShellApp, ui: &mut Ui, rect: Rect, proj: &Proj) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let cy = rect.center().y;
    let resp = ui
        .interact(
            rect,
            Id::unique(("bt-row", proj.address.as_str())),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let main_color = if proj.connected {
        palette.primary
    } else if hovered {
        palette.secondary
    } else {
        palette.text
    };
    let glyph = icons::bluetooth_device_icon(&proj.icon_name, proj.connected);
    icon(
        app,
        &painter,
        glyph,
        pos2(rect.min.x + 14.0, cy),
        28.0,
        main_color,
    );

    let forget_resp = if proj.known {
        let frect = Rect::from_center_size(pos2(rect.max.x - SPACE_SM - 8.0, cy), vec2(24.0, 24.0));
        let r = ui
            .interact(
                frect,
                Id::unique(("bt-forget", proj.address.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if r.hovered() {
            palette.secondary
        } else {
            palette.muted
        };
        icon(app, &painter, icons::FORGET, frect.center(), 16.0, color);
        Some(r)
    } else {
        None
    };

    let label_x = rect.min.x + 28.0 + SPACE_SM;
    let avail = (rect.max.x - SPACE_SM - label_x).max(0.0);
    let title_font = text(FONT_SM);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let label = crate::shapes::elide_right(&painter, &proj.name, &title_font, avail);
    let second_line = proj
        .pending
        .map(|status| status.label().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if proj.detail.is_empty() {
                None
            } else {
                Some(proj.detail.clone())
            }
        });
    let two_line = second_line.is_some();
    let sub_font = mono_regular(FONT_XS);
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let lines_h = if two_line { title_h + sub_h } else { title_h };
    let ty = rect.min.y + (rect.height() - lines_h) / 2.0;
    text_left(
        &painter,
        label_x,
        ty + title_h / 2.0,
        &label,
        &title_font,
        main_color,
    );
    if let Some(second) = &second_line {
        text_left(
            &painter,
            label_x,
            ty + title_h + sub_h / 2.0,
            second,
            &sub_font,
            palette.muted,
        );
    }

    if forget_resp.as_ref().is_some_and(|r| r.clicked()) {
        app.bt_pending.insert(
            proj.address.clone(),
            (BtPending::Forgetting, Instant::now()),
        );
        app.request_exec(
            ExecTag::BluetoothDevice {
                action: "forget".to_string(),
                address: proj.address.clone(),
            },
            "bluetooth-device",
            &["forget".to_string(), proj.address.clone()],
        );
        return;
    }
    if resp.clicked() {
        let (action, pending) = if proj.connected {
            ("disconnect", BtPending::Disconnecting)
        } else if proj.known {
            ("connect", BtPending::Connecting)
        } else {
            ("pair", BtPending::Connecting)
        };
        app.bt_pending
            .insert(proj.address.clone(), (pending, Instant::now()));
        app.request_exec(
            ExecTag::BluetoothDevice {
                action: action.to_string(),
                address: proj.address.clone(),
            },
            "bluetooth-device",
            &[action.to_string(), proj.address.clone()],
        );
    }
}

fn paint_hero(app: &mut ShellApp, ui: &mut Ui, x: f32, y: f32, inner_w: f32) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let cy = y + HERO_H / 2.0;
    let powered = app.bt_powered;
    let count = app.bt_connected_count;
    let icon_name = icons::bluetooth_icon(powered, count > 0);
    icon(
        app,
        &painter,
        icon_name,
        pos2(x + 12.0, cy),
        24.0,
        if powered {
            palette.primary
        } else {
            palette.muted
        },
    );
    let title_font = text(FONT_SM);
    let sub_font = mono_regular(FONT_XS);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let label_x = x + 24.0 + SPACE_SM;
    let ty = y + (HERO_H - title_h - sub_h) / 2.0;
    text_left(
        &painter,
        label_x,
        ty + title_h / 2.0,
        "Bluetooth",
        &title_font,
        palette.text,
    );
    let subtitle = if !app.bt_available {
        "no adapter".to_string()
    } else if !powered {
        "turned off".to_string()
    } else if count == 1 {
        "1 connected".to_string()
    } else if count > 1 {
        format!("{count} connected")
    } else {
        "on".to_string()
    };
    text_left(
        &painter,
        label_x,
        ty + title_h + sub_h / 2.0,
        &subtitle,
        &sub_font,
        palette.muted,
    );

    if app.bt_available {
        let action_icon = if powered {
            icons::BLUETOOTH_OFF
        } else {
            icons::BLUETOOTH
        };
        let busy = app.in_flight_exec.contains(&ExecArea::BluetoothPanel);
        let rect = Rect::from_center_size(pos2(x + inner_w - 10.0, cy), vec2(24.0, 24.0));
        let resp = ui
            .interact(rect, Id::unique("bt-power-action"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if busy {
            palette.muted
        } else if resp.hovered() {
            palette.secondary
        } else {
            palette.text
        };
        icon(app, &painter, action_icon, rect.center(), 20.0, color);
        if resp.clicked() && !busy {
            let arg = if powered { "off" } else { "on" };
            app.request_exec(
                ExecTag::BluetoothPower,
                "bluetooth-power",
                &[arg.to_string()],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_names_filtered() {
        assert!(is_machine_name("", "AA:BB:CC:DD:EE:FF"));
        assert!(is_machine_name("AA:BB:CC:DD:EE:FF", "AA:BB:CC:DD:EE:FF"));
        assert!(is_machine_name("00001101-0000-1000-8000-00805f9b34fb", "X"));
        assert!(is_machine_name("0123456789abcdef0123456789abcdef", "X"));
        assert!(is_machine_name("0x1234", "X"));
        assert!(is_machine_name("11:22:33:44:55:66", "X"));
        assert!(!is_machine_name("WH-1000XM5", "AA:BB:CC:DD:EE:FF"));
        assert!(!is_machine_name("My Speaker", "X"));
    }
}
