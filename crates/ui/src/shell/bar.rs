//! Top bar painting: workspace switcher (left), centred clock, and
//! the indicator segments between them. Geometry mirrors the QML bar
//! exactly (see `modules/bar/Bar.qml` and siblings): every segment is
//! full bar height (32px) so bottom borders share one line; neighbours
//! tuck under the clock by its 12px chamfer cut.

use std::collections::HashSet;

use egui::{Align2, Color32, FontId, Id, Painter, Rect, Sense, Ui, pos2, vec2};

use super::ShellApp;
use super::border::{CornerCuts, Sides, fill_panel, panel_border};
use crate::shapes;
use crate::theme::{FONT_BASE, SPACE_LG, SPACE_SM, SPACE_XS, SPACE_XXS, text};

pub const BAR_HEIGHT: f32 = SPACE_LG; // 32
pub const CHAMFER_CUT: f32 = SPACE_SM; // 12

pub fn paint(app: &mut ShellApp, ui: &mut Ui, output: &str) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    if rect.height() <= 0.0 || rect.width() <= 0.0 {
        return;
    }
    paint_workspaces(app, ui, &painter, rect);
    let clock_rect = clock_geometry(&painter, rect);
    // Neighbours first (the clock paints over their chamfer tucks,
    // z-order as in Bar.qml: clock z=1, tray z=1, power z=2).
    super::indicators::paint_audio(app, ui, clock_rect, rect);
    super::indicators::paint_connectivity(app, ui, clock_rect, rect);
    paint_clock(app, ui, &painter, rect);
    let power_x = rect.max.x - 44.0;
    let tray_w = tray_width(app);
    app.bar_rects.tray = egui::Rect::from_min_size(
        egui::pos2(power_x + CHAMFER_CUT - tray_w, rect.min.y),
        egui::vec2(tray_w, BAR_HEIGHT),
    );
    super::indicators::paint_performance(app, ui, app.bar_rects.tray.min.x + CHAMFER_CUT, rect);
    super::indicators::paint_tray(app, ui, output);
    super::indicators::paint_power(app, ui, rect);
    let _ = (SPACE_XS, SPACE_XXS);
}

/// Tray segment width: cells of 32px with 8px spacing plus a 12px
/// right inset; 0 (segment hidden) while no item is non-passive.
pub fn tray_width(app: &ShellApp) -> f32 {
    let count = app
        .tray_items
        .iter()
        .filter(|item| item.status != "Passive")
        .count();
    if count == 0 {
        0.0
    } else {
        count as f32 * 32.0 + (count - 1) as f32 * SPACE_XS + SPACE_SM
    }
}

fn clock_geometry(painter: &egui::Painter, bar: Rect) -> Rect {
    let font = text(FONT_BASE);
    let measured = shapes::text_width(painter, "00:00", &font);
    let width = measured + 2.0 * SPACE_LG;
    Rect::from_min_size(
        egui::pos2(bar.min.x + (bar.width() - width) / 2.0, bar.min.y),
        egui::vec2(width, BAR_HEIGHT),
    )
}

fn centered_text(painter: &Painter, rect: Rect, text: &str, font: &FontId, color: Color32) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font.clone(),
        color,
    );
}

/// Workspace ids shown by the switcher, the active-here id, and the
/// disabled set (active on another monitor), per `WorkspaceSwitcher.qml`.
fn workspace_slots(app: &ShellApp) -> (Vec<i64>, i64, HashSet<i64>) {
    let slot_count = (app.hypr.monitors.len().max(1) * 2) as i64;
    let mut seen: HashSet<i64> = HashSet::new();
    for ws in &app.hypr.workspaces {
        if ws.id > 0 {
            seen.insert(ws.id);
        }
    }
    for mon in &app.hypr.monitors {
        if let Some(active) = &mon.active_workspace
            && active.id > 0
        {
            seen.insert(active.id);
        }
    }
    let mut ids: Vec<i64> = (1..=slot_count).collect();
    for id in seen {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.sort_unstable();

    let active_here = app
        .hypr
        .monitors
        .iter()
        .find(|m| m.focused)
        .and_then(|m| m.active_workspace.as_ref())
        .map(|w| w.id)
        .unwrap_or(-1);

    let disabled = disabled_workspace_ids(&app.hypr.monitors, active_here);
    (ids, active_here, disabled)
}

fn paint_workspaces(app: &mut ShellApp, ui: &mut Ui, painter: &Painter, bar: Rect) {
    let palette = app.tokens.palette;
    let (ids, active_here, disabled) = workspace_slots(app);
    let button_w = 36.0f32; // (bar 32 - 2*4 padding) * 1.5
    let button_h = BAR_HEIGHT - 2.0 * SPACE_XXS; // 24
    let segment_w = ids.len() as f32 * button_w + 2.0 * SPACE_SM;
    let segment = Rect::from_min_size(bar.min, vec2(segment_w, BAR_HEIGHT));
    fill_panel(
        painter,
        segment,
        CornerCuts::BR,
        CHAMFER_CUT,
        palette.surface,
    );
    panel_border(
        painter,
        segment,
        CornerCuts::BR,
        CHAMFER_CUT,
        2.0,
        Sides::NO_TOP_LEFT,
        palette.primary,
    );
    let font = text(FONT_BASE);
    for (index, id) in ids.iter().enumerate() {
        let brect = Rect::from_min_size(
            pos2(
                segment.min.x + 2.0 * SPACE_XXS + index as f32 * button_w,
                segment.min.y + SPACE_XXS,
            ),
            vec2(button_w, button_h),
        );
        let is_active = *id == active_here;
        let is_disabled = disabled.contains(id);
        if is_active {
            shapes::fill_rect(painter, brect, palette.alt_surface);
        }
        let enabled = !is_active && !is_disabled;
        let mut color = if is_active {
            palette.primary
        } else if is_disabled {
            palette.muted
        } else {
            palette.text
        };
        if enabled {
            let response = ui
                .interact(brect, Id::unique(("workspace-button", *id)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let (hovered, clicked) = (response.hovered(), response.clicked());
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if hovered {
                color = palette.secondary;
            }
            if clicked && let Err(error) = zerodyne_core::hyprland::focus_workspace(*id) {
                eprintln!("zerodyne: workspace focus failed: {error}");
            }
        }
        centered_text(painter, brect, &id.to_string(), &font, color);
    }
}

fn paint_clock(app: &mut ShellApp, ui: &mut Ui, painter: &Painter, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let font = text(FONT_BASE);
    let now = zerodyne_core::clock::now();
    let time_text = format!("{:02}:{:02}", now.hour, now.minute);
    // Stable width from the widest-case sample, as in DateClock.qml.
    let rect = clock_geometry(painter, bar);
    app.bar_rects.clock = rect;
    fill_panel(
        painter,
        rect,
        CornerCuts::BOTTOM,
        CHAMFER_CUT,
        palette.surface,
    );
    panel_border(
        painter,
        rect,
        CornerCuts::BOTTOM,
        CHAMFER_CUT,
        2.0,
        Sides::NO_TOP,
        palette.primary,
    );
    let response = ui
        .interact(rect, Id::unique("bar-clock"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let (hovered, clicked) = (response.hovered(), response.clicked());
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if hovered {
        palette.secondary
    } else {
        palette.primary
    };
    if clicked {
        app.calendar_open = !app.calendar_open;
    }
    centered_text(painter, rect, &time_text, &font, color);
    rect
}

/// Disabled = active on another monitor (QML `ws.active`, which
/// quickshell computes itself; Hyprland's JSON has no such field).
fn disabled_workspace_ids(
    monitors: &[zerodyne_core::hyprland::MonitorInfo],
    active_here: i64,
) -> HashSet<i64> {
    monitors
        .iter()
        .filter_map(|m| m.active_workspace.as_ref().map(|w| w.id))
        .filter(|id| *id > 0 && *id != active_here)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerodyne_core::hyprland::{MonitorInfo, WorkspaceRef};

    fn monitor(id: i64, name: &str, active_ws: i64) -> MonitorInfo {
        MonitorInfo {
            id,
            name: name.to_string(),
            active_workspace: Some(WorkspaceRef {
                id: active_ws,
                name: active_ws.to_string(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn disabled_are_other_monitors_actives() {
        let monitors = vec![monitor(0, "DP-2", 1), monitor(1, "HDMI-A-1", 2)];
        assert_eq!(disabled_workspace_ids(&monitors, 1), HashSet::from([2]));
        assert_eq!(disabled_workspace_ids(&monitors, 2), HashSet::from([1]));
        assert!(disabled_workspace_ids(&monitors, -1).len() == 2);
    }
}
