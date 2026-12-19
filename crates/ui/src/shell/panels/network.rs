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
use crate::theme::{FONT_SM, FONT_XS, SPACE_MD, SPACE_SM, SPACE_XS, mono_regular, text};

const PADDING: f32 = SPACE_MD;
const HERO_H: f32 = 32.0;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_network {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let link = app.link.clone();
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), text(FONT_SM), palette.text)
        .size()
        .y;
    let small_h = painter
        .layout_no_wrap("Ag".to_string(), mono_regular(FONT_XS), palette.text)
        .size()
        .y;

    // Width: widest measured need (wifi rows / hero), floored/capped.
    let mut inner_w = 352.0f32;
    for net in &app.wifi_networks {
        let w = shapes::text_width(&painter, &net.ssid, &text(FONT_SM)) + 14.0 + 8.0 + 48.0;
        inner_w = inner_w.max(w);
    }
    if let Some(link) = &link {
        let hero_w =
            24.0 + SPACE_SM
                + shapes::text_width(&painter, &link.title(), &text(FONT_SM)).max(
                    shapes::text_width(&painter, &link.subtitle(), &mono_regular(FONT_XS)),
                )
                + SPACE_SM
                + 52.0;
        inner_w = inner_w.max(hero_w);
    }
    inner_w = inner_w.clamp(352.0, 512.0);
    let card_w = inner_w + 2.0 * PADDING;

    let error = app.network_error.clone();
    let error_h = error
        .as_ref()
        .map(|e| wrapped_height(&painter, inner_w, e, &text(FONT_SM)))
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
            &text(FONT_SM),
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
        paint_stats(app, &painter, body.min.x, y, link);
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

fn paint_hero(app: &mut ShellApp, ui: &mut Ui, _card: &Rect, x: f32, y: f32, inner_w: f32) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let link = app.link.clone();
    let (link_type, signal_pct) = match &link {
        Some(l) => (l.link_type.as_str(), l.signal_pct.unwrap_or(0)),
        None => ("off", 0),
    };
    let cy = y + HERO_H / 2.0;
    icon(
        app,
        &painter,
        icons::link_icon(link_type, signal_pct as f32),
        pos2(x + 12.0, cy),
        24.0,
        palette.primary,
    );
    let title = link
        .as_ref()
        .map(|l| l.title())
        .unwrap_or_else(|| "Disconnected".to_string());
    let subtitle = link
        .as_ref()
        .map(|l| l.subtitle())
        .unwrap_or_else(|| "no route".to_string());
    let label_x = x + 24.0 + SPACE_SM;
    let title_font = text(FONT_SM);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let sub_font = mono_regular(FONT_XS);
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let labels_h = title_h + sub_h;
    let ty = y + (HERO_H - labels_h) / 2.0;
    text_left(
        &painter,
        label_x,
        ty + title_h / 2.0,
        &crate::shapes::elide_right(
            &painter,
            &title,
            &title_font,
            (x + inner_w - 52.0 - label_x).max(0.0),
        ),
        &title_font,
        palette.text,
    );
    text_left(
        &painter,
        label_x,
        ty + title_h + sub_h / 2.0,
        &crate::shapes::elide_right(
            &painter,
            &subtitle,
            &sub_font,
            (x + inner_w - 52.0 - label_x).max(0.0),
        ),
        &sub_font,
        palette.muted,
    );

    // Actions: QR always; disconnect only on wifi.
    let qr_cx = x + inner_w - 10.0;
    let qr_rect = Rect::from_center_size(pos2(qr_cx, cy), vec2(24.0, 24.0));
    let qr_resp = ui
        .interact(qr_rect, Id::unique("hero-qr"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let qr_color = if qr_resp.hovered() {
        palette.secondary
    } else {
        palette.text
    };
    icon(app, &painter, icons::QR, qr_rect.center(), 20.0, qr_color);
    if qr_resp.clicked() {
        app.open_qr = true;
        app.open_network = false;
        app.open_bluetooth = false;
    }
    if link_type == "wifi" {
        let disc_cx = qr_cx - 32.0;
        let disc_rect = Rect::from_center_size(pos2(disc_cx, cy), vec2(24.0, 24.0));
        let disc_resp = ui
            .interact(disc_rect, Id::unique("hero-disconnect"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let disc_color = if disc_resp.hovered() {
            palette.secondary
        } else {
            palette.text
        };
        icon(
            app,
            &painter,
            icons::WIFI_OFF,
            disc_rect.center(),
            20.0,
            disc_color,
        );
        if disc_resp.clicked()
            && app.request_exec(ExecTag::NetworkDisconnect, "wifi-disconnect", &[])
        {
            app.network_busy = true;
        }
    }
}

fn paint_stats(app: &ShellApp, painter: &egui::Painter, x: f32, y: f32, link: &LinkView) {
    let palette = app.tokens.palette;
    let loss_bad = link.internet_loss_pct > 0;
    let pairs: Vec<(String, String, bool)> = vec![
        (
            "Ping".into(),
            model::format_ms(link.internet_ping_avg_ms),
            false,
        ),
        (
            "Packet Loss".into(),
            format!("{}%", link.internet_loss_pct),
            loss_bad,
        ),
        (
            "Receiving".into(),
            model::format_rate(link.download_bps),
            false,
        ),
        ("Sending".into(), model::format_rate(link.upload_bps), false),
        (
            "Downloaded".into(),
            model::format_bytes(link.rx_bytes),
            false,
        ),
        ("Uploaded".into(), model::format_bytes(link.tx_bytes), false),
        (
            "IP Address".into(),
            link.ip.clone().unwrap_or_else(|| "--".into()),
            false,
        ),
        (
            "Gateway".into(),
            link.gateway.clone().unwrap_or_else(|| "--".into()),
            false,
        ),
    ];
    let label_font = text(FONT_XS);
    let value_font = mono_regular(FONT_XS);
    let row_h = painter
        .layout_no_wrap("Ag".to_string(), value_font.clone(), palette.text)
        .size()
        .y;
    // Column widths from the widest label/value in each of the two
    // label:value pair columns (4-col grid, 16 column spacing).
    let text_w = |s: &str, font: &egui::FontId| shapes::text_width(painter, s, font);
    let col = |pair_indexes: [usize; 4], is_label: bool| -> f32 {
        pair_indexes
            .iter()
            .map(|&i| {
                if is_label {
                    text_w(&pairs[i].0, &label_font)
                } else {
                    text_w(&pairs[i].1, &value_font)
                }
            })
            .fold(0.0, f32::max)
    };
    let w_label0 = col([0, 2, 4, 6], true);
    let w_value0 = col([0, 2, 4, 6], false).max(text_w("100.000 Mb/s", &value_font));
    let w_label1 = col([1, 3, 5, 7], true);
    let x0 = x;
    let x1 = x0 + w_label0 + SPACE_MD;
    let x2 = x1 + w_value0 + SPACE_MD;
    let x3 = x2 + w_label1 + SPACE_MD;
    let xs = [x0, x1, x2, x3];
    for (i, (label, value, alert)) in pairs.iter().enumerate() {
        let row = i / 2;
        let pair_col = i % 2;
        let row_y = y + row as f32 * (row_h + 4.0);
        let cy = row_y + row_h / 2.0;
        text_left(
            painter,
            xs[pair_col * 2],
            cy,
            label,
            &label_font,
            palette.muted,
        );
        let color = if *alert {
            palette.tertiary
        } else {
            palette.text
        };
        text_left(painter, xs[pair_col * 2 + 1], cy, value, &value_font, color);
    }
    let _ = (pos2, vec2, SPACE_XS);
}

fn paint_band(
    app: &mut ShellApp,
    ui: &mut Ui,
    x: f32,
    y: f32,
    inner_w: f32,
    label_h: f32,
    band: &model::BandView,
) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    section_label(&painter, x, y + label_h / 2.0, "Band", palette.muted);
    let font = text(FONT_SM);
    let mut options: Vec<String> = vec!["auto".to_string()];
    options.extend(band.available.iter().cloned());
    let labels: Vec<String> = options
        .iter()
        .map(|v| {
            if v == "auto" {
                "Auto".to_string()
            } else {
                format!("{v} GHz")
            }
        })
        .collect();
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| shapes::text_width(&painter, l, &font))
        .collect();
    let total: f32 =
        widths.iter().sum::<f32>() + SPACE_SM * (options.len().saturating_sub(1) as f32);
    let mut ox = x + inner_w - total;
    for (value, label) in options.iter().zip(labels.iter()) {
        let w = shapes::text_width(&painter, label, &font);
        let rect = Rect::from_min_size(pos2(ox, y), vec2(w, label_h));
        let resp = ui
            .interact(
                rect,
                Id::unique(("band-option", value.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let selected = band.selected == *value;
        let color = if selected {
            palette.primary
        } else if resp.hovered() {
            palette.secondary
        } else {
            palette.text
        };
        text_left(&painter, ox, y + label_h / 2.0, label, &font, color);
        if resp.clicked() {
            app.request_exec(
                ExecTag::NetworkBandSet {
                    value: value.clone(),
                },
                "wifi-band",
                std::slice::from_ref(value),
            );
        }
        ox += w + SPACE_SM;
    }
    let _ = PointerButton::Primary;
}
