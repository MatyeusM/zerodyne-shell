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
use crate::theme::{
    FONT_BODY, FONT_DETAIL, FONT_HEADING, ICON_ACTION, ICON_HEADER, SPACE_MD, SPACE_SM, SPACE_XS,
    text, text_medium,
};

const INNER_W: f32 = 300.0; // QML content floor
const PADDING: f32 = SPACE_MD;
const HERO_H: f32 = crate::theme::ROW_DOUBLE;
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
        .layout_no_wrap("Ag".to_string(), text(FONT_BODY), palette.text)
        .size()
        .y;
    let title_h = label_h;
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), text_medium(FONT_DETAIL), palette.muted)
        .size()
        .y;

    let (connected, known, discovered) = project(app);
    let error = app.bt_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, INNER_W, e, &text(FONT_BODY)))
        .unwrap_or(0.0);

    let row_h = |p: &Proj| -> f32 {
        let two_line = p.pending.is_some() || !p.detail.is_empty();
        let lines = if two_line { title_h + sub_h } else { title_h };
        (lines + SPACE_XS).max(if two_line {
            crate::theme::ROW_DOUBLE
        } else {
            crate::theme::ROW_SINGLE
        })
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
            &text(FONT_BODY),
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
            &text(FONT_BODY),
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

mod header;
mod rows;
use header::paint_hero;
use rows::{paint_row, paint_scroll_list};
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
