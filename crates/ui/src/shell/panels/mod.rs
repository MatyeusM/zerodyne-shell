//! Floating panels on the fullscreen Overlay surface: a transparent
//! scrim (click outside any card closes all), then each open card.
//! (QML gave every panel its own fullscreen window; one shared
//! surface reproduces the same visuals and close semantics.)
//!
//! Escape closes all panels (each QML panel closed itself on
//! Escape). The power panel is the only dimmed scrim (rgba 0.6).

pub mod audio;
pub mod bluetooth;
pub mod calendar;
pub mod launcher;
pub mod lock;
pub mod network;
pub mod performance;
pub mod power;
pub mod qr;
pub mod tray_menu;

use egui::{Color32, Id, Rect, Sense, Ui};

use super::ShellApp;
use super::border::CornerCuts;
use super::border::panel as card_panel;

pub const PANEL_TOP: f32 = 40.0; // Spacing.lg + Spacing.xs below the bar
pub const CHAMFER: f32 = 12.0;
pub const CARD_BORDER: f32 = 2.0;

pub fn paint(app: &mut ShellApp, ui: &mut Ui) {
    enforce_exclusive(app);
    let screen = ui.max_rect();
    if screen.width() <= 0.0 || screen.height() <= 0.0 {
        return;
    }
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        close_all(app);
    }
    let painter = ui.painter().clone();
    if app.open_power {
        crate::shapes::fill_rect(
            &painter,
            screen,
            Color32::from_rgba_unmultiplied(0, 0, 0, 153), // rgba(0,0,0,0.6)
        );
    }
    // Scrim interact goes in first (behind every card): card widgets
    // interact later in the same pass and win clicks inside cards.
    let scrim = ui.interact(screen, Id::unique("panels-scrim"), Sense::click());
    let scrim_clicked = scrim.clicked();

    calendar::paint(app, ui, screen);
    audio::paint(app, ui, screen);
    network::paint(app, ui, screen);
    bluetooth::paint(app, ui, screen);
    performance::paint(app, ui, screen);
    power::paint(app, ui, screen);
    qr::paint(app, ui, screen);
    tray_menu::paint(app, ui, screen);
    paint_perf_tooltip(app, ui);

    if scrim_clicked {
        close_all(app);
    }
}

pub fn close_all(app: &mut ShellApp) {
    app.calendar_open = false;
    app.open_audio = false;
    app.open_network = false;
    app.open_bluetooth = false;
    app.open_qr = false;
    app.open_performance = false;
    app.open_power = false;
    app.tray_menu_open = false;
    app.tray_menu = None;
    app.tray_menu_opened_at = None;
}

/// Standard card frame: surface fill + 2px primary chamfered ring.
pub fn card_frame(ui: &Ui, app: &ShellApp, rect: Rect, cuts: CornerCuts) {
    card_panel(
        ui.painter(),
        rect,
        cuts,
        CHAMFER,
        app.tokens.palette.surface,
        CARD_BORDER,
        app.tokens.palette.primary,
    );
}

/// Inner content rect for a card rect given uniform padding.
pub fn inner(rect: Rect, padding: f32) -> Rect {
    rect.shrink(padding)
}

fn paint_perf_tooltip(app: &mut ShellApp, ui: &mut Ui) {
    if !app.perf_tooltip || app.open_performance {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let font = crate::theme::text(crate::theme::FONT_BODY);
    let label = app.perf_top_source();
    let text_w = crate::shapes::text_width(&painter, label, &font);
    let rect = Rect::from_min_size(
        egui::pos2(
            (app.bar_rects.perf.min.x).max(0.0),
            app.bar_rects.perf.max.y + 4.0,
        ),
        egui::vec2(text_w + 24.0, 20.0 + 24.0 - 12.0),
    );
    // Tooltip.qml: surface fill, 1px muted square border, 12px padding.
    crate::shapes::fill_rect(&painter, rect, palette.surface);
    crate::shapes::stroke_chamfer(
        &painter,
        rect,
        crate::shapes::Cuts::NONE,
        1.0,
        palette.muted,
    );
    crate::shell::widgets::text_center(&painter, rect, label, &font, palette.text);
}

/// Only one panel/menu may be open at a time. Toggles happen in
/// the bar pass (which paints before this surface), so enforce
/// here: the flag that newly opened this frame wins, the rest
/// close. (QML got this for free from stacked fullscreen scrims.)
fn enforce_exclusive(app: &mut ShellApp) {
    fn flags(app: &ShellApp) -> [bool; 8] {
        [
            app.calendar_open,
            app.open_audio,
            app.open_network,
            app.open_bluetooth,
            app.open_qr,
            app.open_performance,
            app.open_power,
            app.tray_menu_open,
        ]
    }
    fn set_flag(app: &mut ShellApp, index: usize, value: bool) {
        match index {
            0 => app.calendar_open = value,
            1 => app.open_audio = value,
            2 => app.open_network = value,
            3 => app.open_bluetooth = value,
            4 => app.open_qr = value,
            5 => app.open_performance = value,
            6 => app.open_power = value,
            7 => {
                app.tray_menu_open = value;
                if !value {
                    app.tray_menu = None;
                }
            }
            _ => unreachable!(),
        }
    }
    let cur = flags(app);
    if cur.iter().filter(|&&f| f).count() <= 1 {
        app.prev_open_flags = cur;
        return;
    }
    let winner = (0..8)
        .find(|&i| cur[i] && !app.prev_open_flags[i])
        .or_else(|| (0..8).find(|&i| app.prev_open_flags[i] && cur[i]))
        .or_else(|| (0..8).find(|&i| cur[i]));
    if let Some(winner) = winner {
        for (i, &is_open) in cur.iter().enumerate() {
            if i != winner && is_open {
                set_flag(app, i, false);
            }
        }
    }
    app.prev_open_flags = flags(app);
}
