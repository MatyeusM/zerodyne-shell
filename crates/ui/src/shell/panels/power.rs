//! Power menu (`PowerPanel.qml`): centred card (32px padding) with
//! LOGOUT / LOCK / RESTART / SHUTDOWN entries; the dimmed scrim is
//! painted by `panels::paint`. Activation is dropped entirely while
//! a power exec is in flight — including LOCK (QML behaviour).

use egui::{Id, Rect, Sense, Ui, pos2, vec2};

use super::card_frame;
use crate::icons;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{icon, text_center};
use crate::shell::worker::{ExecArea, ExecTag};
use crate::theme::{FONT_SM, SPACE_LG, SPACE_SM, text};

const PADDING: f32 = SPACE_LG;
const ICON_SIZE: f32 = 64.0;

struct Entry {
    label: &'static str,
    icon: &'static str,
    action: &'static str, // "" for LOCK (in-process, no exec op)
}

const ENTRIES: [Entry; 4] = [
    Entry {
        label: "LOGOUT",
        icon: icons::POWER_LOGOUT,
        action: "logout",
    },
    Entry {
        label: "LOCK",
        icon: icons::LOCK,
        action: "",
    },
    Entry {
        label: "RESTART",
        icon: icons::POWER_RESTART,
        action: "restart",
    },
    Entry {
        label: "SHUTDOWN",
        icon: icons::POWER_SHUTDOWN,
        action: "shutdown",
    },
];

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.open_power {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let font = text(FONT_SM);
    let label_h = painter
        .layout_no_wrap("Ag".to_string(), font.clone(), palette.text)
        .size()
        .y;
    let widths: Vec<f32> = ENTRIES
        .iter()
        .map(|entry| crate::shapes::text_width(&painter, entry.label, &font).max(ICON_SIZE))
        .collect();
    let total_w: f32 = widths.iter().sum::<f32>() + SPACE_LG * (ENTRIES.len() - 1) as f32;
    let card_w = total_w + 2.0 * PADDING;
    let card_h = 2.0 * PADDING + ICON_SIZE + SPACE_SM + label_h;
    let rect = Rect::from_center_size(screen.center(), vec2(card_w, card_h));
    card_frame(ui, app, rect, CornerCuts::TL_BR);
    let busy = app.in_flight_exec.contains(&ExecArea::PowerPanel);

    let mut x = rect.min.x + PADDING;
    for (entry, width) in ENTRIES.iter().zip(widths.iter()) {
        let col = Rect::from_min_size(
            pos2(x, rect.min.y + PADDING),
            vec2(*width, ICON_SIZE + SPACE_SM + label_h),
        );
        let resp = ui
            .interact(
                col,
                Id::unique(("power-entry", entry.label)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if resp.hovered() && !busy {
            palette.secondary
        } else {
            palette.text
        };
        icon(
            app,
            &painter,
            entry.icon,
            pos2(col.center().x, col.min.y + ICON_SIZE / 2.0),
            48.0, // glyph ink ~46px in the 64px box, as in QML
            color,
        );
        text_center(
            &painter,
            Rect::from_min_size(
                pos2(col.min.x, col.min.y + ICON_SIZE + SPACE_SM),
                vec2(*width, label_h),
            ),
            entry.label,
            &font,
            color,
        );
        if resp.clicked() && !busy {
            if entry.action.is_empty() {
                // LOCK: go through ShellApp::lock (requests surfaces +
                // sends LockRequested). Sending the event alone
                // locks the compositor with no lock surfaces
                // desired — Hyprland's fail-safe then crashes the
                // lock presentation ("oopsiedaisy").
                let _ = app.lock();
            } else {
                app.request_exec(
                    ExecTag::Power {
                        action: entry.action.to_string(),
                    },
                    "power",
                    &[entry.action.to_string()],
                );
            }
            app.open_power = false;
        }
        x += width + SPACE_LG;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Tokens;
    use std::sync::Arc;

    /// Clicking LOCK must put the shell into the locked state
    /// (desired lock surfaces), not just notify the backend —
    /// the latter locks the compositor with no surfaces and
    /// Hyprland's fail-safe crashes the lock presentation.
    #[test]
    fn lock_entry_sets_locked_state() {
        let core = Arc::new(zerodyne_core::Core::new());
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = ShellApp::new(core, Tokens::shell(true), tx);
        app.open_power = true;

        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(2560.0, 1440.0));

        // Replicate paint()'s layout to find the LOCK column centre.
        let mut lock_center = egui::Pos2::ZERO;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(1.0),
                focused: true,
                ..Default::default()
            },
            |ui| {
                let painter = ui.painter().clone();
                let font = text(FONT_SM);
                let label_h = painter
                    .layout_no_wrap("Ag".to_string(), font.clone(), egui::Color32::WHITE)
                    .size()
                    .y;
                let widths: Vec<f32> = ENTRIES
                    .iter()
                    .map(|e| crate::shapes::text_width(&painter, e.label, &font).max(ICON_SIZE))
                    .collect();
                let total_w: f32 =
                    widths.iter().sum::<f32>() + SPACE_LG * (ENTRIES.len() - 1) as f32;
                let card_w = total_w + 2.0 * PADDING;
                let card_h = 2.0 * PADDING + ICON_SIZE + SPACE_SM + label_h;
                let rect = Rect::from_center_size(screen.center(), vec2(card_w, card_h));
                let lock_x = rect.min.x + PADDING + widths[0] + SPACE_LG;
                lock_center = pos2(
                    lock_x + widths[1] / 2.0,
                    rect.min.y + PADDING + (ICON_SIZE + SPACE_SM + label_h) / 2.0,
                );
                paint(&mut app, ui, screen);
            },
        );
        out.textures_delta.clear();
        assert!(
            app.lock_state() == crate::shell::LockState::Unlocked,
            "paint without click must not lock"
        );

        let button = |pressed: bool| egui::Event::PointerButton {
            pos: lock_center,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for (time, events) in [
            (2.0, vec![egui::Event::PointerMoved(lock_center)]),
            (2.1, vec![button(true)]),
            (2.2, vec![button(false)]),
        ] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| paint(&mut app, ui, screen),
            );
            out.textures_delta.clear();
        }
        assert_eq!(app.lock_state(), crate::shell::LockState::Locking);
        assert!(!app.open_power, "LOCK click must close the power panel");
    }
}
