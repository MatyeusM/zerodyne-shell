//! Bar indicators: audio, connectivity, performance, power.
//! Segment geometry/paint mirrors the QML modules; interactions are
//! routed to `ShellApp` exec requests (single-flight) and panel
//! toggles. Wheel stepping on the audio zones accumulates fractional
//! notches in `ShellApp` exactly like the QML `angleDelta` counters.

use egui::{PointerButton, Rect, Sense, Ui, pos2, vec2};

use super::ShellApp;
use super::bar::{BAR_FONT_SIZE, BAR_HEIGHT, CHAMFER_CUT};
use super::border::{CornerCuts, Sides, fill_panel, panel_border};
use super::widgets::{icon, text_right};
use crate::icons;
use crate::shapes;
use crate::theme::{BAR_INDICATOR_WIDTH, SPACE_SM, SPACE_XS, text};

// Target 16 px of visible ink. Reserve extra room for viewBox padding
// without changing the icon scale in panels or the tray hit areas.
const TRAY_SIZE: f32 = BAR_FONT_SIZE + 2.0;
const ICON_SIZE: f32 = BAR_FONT_SIZE + 4.0;
const LINK_SIZE: f32 = BAR_FONT_SIZE + 2.0;
const GAUGE_SIZE: f32 = BAR_FONT_SIZE + 2.0;
const POWER_SIZE: f32 = BAR_FONT_SIZE + 6.0;

mod audio;
pub use audio::paint_audio;
/// Connectivity segment (right of the clock, tucked under its BR chamfer).
pub fn paint_connectivity(app: &mut ShellApp, ui: &mut Ui, clock_rect: Rect, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let left_edge = clock_rect.max.x - CHAMFER_CUT;
    let segment = Rect::from_min_size(
        pos2(left_edge, bar.min.y),
        vec2(BAR_INDICATOR_WIDTH, BAR_HEIGHT),
    );
    fill_panel(
        &ui.painter().clone(),
        segment,
        CornerCuts::BR,
        CHAMFER_CUT,
        palette.surface,
    );
    panel_border(
        &ui.painter().clone(),
        segment,
        CornerCuts::BR,
        CHAMFER_CUT,
        2.0,
        Sides::NO_TOP_LEFT,
        palette.primary,
    );
    app.bar_rects.connectivity = segment;
    let painter = ui.painter().clone();

    // Two 28x28 touch cells, 12px apart, centred as a pair.
    let cell = 28.0f32;
    let pair_w = cell * 2.0 + SPACE_SM;
    let pair_x = segment.min.x + (BAR_INDICATOR_WIDTH - pair_w) / 2.0;
    let cy = segment.center().y;
    let bt_rect = Rect::from_center_size(pos2(pair_x + cell / 2.0, cy), vec2(cell, cell));
    let wifi_rect = Rect::from_center_size(
        pos2(pair_x + cell + SPACE_SM + cell / 2.0, cy),
        vec2(cell, cell),
    );

    let bt_resp = ui
        .interact(bt_rect, egui::Id::unique("conn-bt"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let wifi_resp = ui
        .interact(wifi_rect, egui::Id::unique("conn-wifi"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    let bt_icon = icons::bluetooth_icon(app.bt_powered, app.bt_connected_count > 0);
    let bt_color = if !app.bt_powered {
        palette.muted
    } else if bt_resp.hovered() {
        palette.primary
    } else {
        palette.text
    };
    icon(
        app,
        &painter,
        bt_icon,
        bt_rect.center(),
        ICON_SIZE,
        bt_color,
    );

    let (link_type, signal_pct) = match &app.link {
        Some(link) => (link.link_type.as_str(), link.signal_pct.unwrap_or(0)),
        None => ("off", 0),
    };
    let wifi_icon = icons::link_icon(link_type, signal_pct as f32);
    let wifi_color = if app.link.is_none() {
        palette.muted
    } else if wifi_resp.hovered() {
        palette.primary
    } else {
        palette.text
    };
    icon(
        app,
        &painter,
        wifi_icon,
        wifi_rect.center(),
        LINK_SIZE,
        wifi_color,
    );

    if bt_resp.clicked_by(PointerButton::Primary) {
        app.open_bluetooth = !app.open_bluetooth;
        app.open_network = false;
    }
    if bt_resp.clicked_by(PointerButton::Secondary) {
        app.request_exec(
            super::worker::ExecTag::BluetoothPower,
            "bluetooth-power",
            &["toggle".to_string()],
        );
    }
    if wifi_resp.clicked_by(PointerButton::Primary) {
        app.open_network = !app.open_network;
        app.open_bluetooth = false;
    }
    segment
}

/// Performance segment (left of tray/power), width 68.
pub fn paint_performance(app: &mut ShellApp, ui: &mut Ui, right_edge: f32, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let width = 68.0f32;
    let segment = Rect::from_min_size(pos2(right_edge - width, bar.min.y), vec2(width, BAR_HEIGHT));
    fill_panel(
        &ui.painter().clone(),
        segment,
        CornerCuts::BL,
        CHAMFER_CUT,
        palette.surface,
    );
    panel_border(
        &ui.painter().clone(),
        segment,
        CornerCuts::BL,
        CHAMFER_CUT,
        2.0,
        Sides::NO_TOP_RIGHT,
        palette.primary,
    );
    app.bar_rects.perf = segment;

    let perf = app.perf.clone();
    let gpu = app.gpu.clone();
    let connected =
        perf.as_ref().is_some_and(|p| p.connected()) || gpu.as_ref().is_some_and(|g| g.connected());
    let cpu_pct = perf.as_ref().map(|p| p.cpu_percent).unwrap_or(0.0) as f32;
    let mem_pct = perf.as_ref().map(|p| p.mem_bar_pct()).unwrap_or(0.0) as f32;
    let vram_pct = gpu.as_ref().map(|g| g.vram_pct).unwrap_or(0.0) as f32;
    let top_pct = cpu_pct.max(mem_pct).max(vram_pct);

    let resp = ui
        .interact(segment, egui::Id::unique("perf-indicator"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    app.perf_tooltip = hovered && connected;
    let color = if hovered {
        palette.primary
    } else if !connected {
        palette.muted
    } else if top_pct >= 90.0 {
        palette.tertiary
    } else if top_pct >= 71.0 {
        palette.warning
    } else {
        palette.text
    };
    icon(
        app,
        &ui.painter().clone(),
        &icons::performance_icon(if connected { top_pct } else { 0.0 }),
        segment.center(),
        GAUGE_SIZE,
        color,
    );
    if resp.clicked() {
        app.open_performance = !app.open_performance;
    }
    segment
}

impl crate::shell::ShellApp {
    pub fn perf_top_source(&self) -> &'static str {
        let cpu = self.perf.as_ref().map(|p| p.cpu_percent).unwrap_or(0.0);
        let mem = self.perf.as_ref().map(|p| p.mem_bar_pct()).unwrap_or(0.0);
        let vram = self.gpu.as_ref().map(|g| g.vram_pct).unwrap_or(0.0);
        if vram >= mem && vram >= cpu {
            "VRAM"
        } else if mem >= cpu {
            "RAM"
        } else {
            "CPU"
        }
    }
}

/// Power segment (far right edge), square with bottom border only.
pub fn paint_power(app: &mut ShellApp, ui: &mut Ui, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let width = 44.0f32;
    let segment = Rect::from_min_size(pos2(bar.max.x - width, bar.min.y), vec2(width, BAR_HEIGHT));
    fill_panel(
        &ui.painter().clone(),
        segment,
        CornerCuts::NONE,
        0.0,
        palette.surface,
    );
    panel_border(
        &ui.painter().clone(),
        segment,
        CornerCuts::NONE,
        0.0,
        2.0,
        Sides::BOTTOM_ONLY,
        palette.primary,
    );
    app.bar_rects.power = segment;
    let resp = ui
        .interact(segment, egui::Id::unique("power-indicator"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if resp.hovered() {
        palette.primary
    } else {
        palette.text
    };
    icon(
        app,
        &ui.painter().clone(),
        icons::POWER_SHUTDOWN,
        segment.center(),
        POWER_SIZE,
        color,
    );
    if resp.clicked() {
        app.open_power = !app.open_power;
    }
    segment
}

mod tray;
pub use tray::paint_tray;
