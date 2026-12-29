//! Application launcher (`LauncherWindow.qml` + `Launcher.qml`):
//! centred fixed-height card (never resizes as the filter narrows),
//! search field, up to 10 results, Up/Down/Enter/Escape, and
//! movement-gated hover selection (hover must not steal keyboard
//! selection when the list rebuilds under a static cursor).

use std::time::Duration;

use egui::{ColorImage, Id, Rect, Sense, TextureHandle, TextureId, Ui, pos2, vec2};
use zerodyne_core::desktop::DesktopEntry;

use super::card_frame;
use crate::shell::ShellApp;
use crate::shell::border::CornerCuts;
use crate::shell::widgets::{
    paint_wrapped, rasterize_svg, text_center, text_field, text_field_id, text_left, wrapped_height,
};
use crate::theme::{
    FONT_BODY, FONT_DETAIL, ICON_APP, SPACE_MD, SPACE_SM, SPACE_XS, text, text_medium,
};

const CARD_W: f32 = 576.0;
const PADDING: f32 = SPACE_MD;
const ROW_H: f32 = crate::theme::ROW_DOUBLE;
const ROWS: usize = 10;

pub fn paint(app: &mut ShellApp, ui: &mut Ui, screen: Rect) {
    if !app.launcher_open {
        return;
    }
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let screen_rect = screen;

    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        app.launcher_open = false;
        return;
    }

    let field_font = text(FONT_BODY);
    let field_line_h = painter
        .layout_no_wrap("Ag".to_string(), field_font.clone(), palette.text)
        .size()
        .y;
    let field_h = field_line_h + 2.0 * SPACE_SM;
    let rows_h = ROWS as f32 * ROW_H + (ROWS - 1) as f32 * SPACE_XS;
    let card_h = 2.0 * PADDING + field_h + SPACE_XS + rows_h;
    let card_rect = Rect::from_center_size(screen_rect.center(), vec2(CARD_W, card_h));

    // Scrim first (behind the card): click outside closes.
    let scrim = ui.interact(screen_rect, Id::unique("launcher-scrim"), Sense::click());
    let scrim_clicked = scrim.clicked();

    // Movement-gated hover arming (see module docs).
    let ptr_pos = ui.ctx().input(|input| input.pointer.latest_pos());
    if !app.hover_armed
        && let Some(pos) = ptr_pos
    {
        match app.hover_anchor {
            None => app.hover_anchor = Some(pos),
            Some(anchor) => {
                if pos.distance_sq(anchor) > SPACE_XS * SPACE_XS {
                    app.hover_armed = true;
                }
            }
        }
    }

    let results: Vec<DesktopEntry> = match &app.launcher_index {
        Some(index) => index.results(&app.launcher_query),
        None => Vec::new(),
    };
    if app.launcher_selected >= results.len() {
        app.launcher_selected = results.len().saturating_sub(1);
    }

    if ui.input(|input| input.key_pressed(egui::Key::ArrowUp)) {
        app.launcher_selected = app.launcher_selected.saturating_sub(1);
    }
    if ui.input(|input| input.key_pressed(egui::Key::ArrowDown))
        && app.launcher_selected + 1 < results.len()
    {
        app.launcher_selected += 1;
    }

    card_frame(ui, app, card_rect, CornerCuts::TL_BR);
    let content_x = card_rect.min.x + PADDING;
    let content_w = CARD_W - 2.0 * PADDING;
    let field_rect = Rect::from_min_size(
        pos2(content_x, card_rect.min.y + PADDING),
        vec2(content_w, field_h),
    );

    if app.launcher_focus_pending {
        ui.ctx().memory_mut(|memory| {
            memory.request_focus(text_field_id("launcher-search"));
        });
        app.launcher_focus_pending = false;
    }
    let outcome = text_field(
        ui,
        field_rect,
        &mut app.launcher_query,
        "Search applications",
        false,
        false,
        palette,
        "launcher-search",
        true,
        true,
    );
    if outcome.changed {
        app.launcher_selected = 0;
        app.hover_armed = false;
        app.hover_anchor = ptr_pos;
    }

    let rows_top = field_rect.max.y + SPACE_XS;
    let mut launched = false;
    for (i, entry) in results.iter().enumerate() {
        let row_rect = Rect::from_min_size(
            pos2(content_x, rows_top + i as f32 * (ROW_H + SPACE_XS)),
            vec2(content_w, ROW_H),
        );
        let selected = i == app.launcher_selected;
        if selected {
            crate::shapes::fill_rect(&painter, row_rect, palette.alt_surface);
        }
        let resp = ui
            .interact(row_rect, Id::unique(("launcher-row", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() && app.hover_armed {
            app.launcher_selected = i;
        }
        if resp.clicked() {
            launch_at(app, &results, i);
            launched = true;
            break;
        }
        paint_row(app, ui, row_rect, entry, selected);
    }
    if outcome.accepted && !launched && !results.is_empty() {
        launch_at(app, &results, app.launcher_selected);
        launched = true;
    }

    if results.is_empty() {
        let msg = "No matching application";
        let font = text(FONT_BODY);
        let h = wrapped_height(&painter, content_w, msg, &font);
        let area = Rect::from_min_size(pos2(content_x, rows_top), vec2(content_w, rows_h));
        text_center(
            &painter,
            Rect::from_center_size(area.center(), vec2(content_w, h.max(1.0))),
            msg,
            &font,
            palette.muted,
        );
        let _ = paint_wrapped;
    }
    if scrim_clicked && !launched {
        app.launcher_open = false;
    }
}

fn paint_row(app: &mut ShellApp, ui: &mut Ui, rect: Rect, entry: &DesktopEntry, selected: bool) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let cy = rect.center().y;
    let icon_rect = Rect::from_center_size(
        pos2(rect.min.x + SPACE_SM + ICON_APP / 2.0, cy),
        egui::Vec2::splat(ICON_APP),
    );
    if let Some(texture) = icon_texture(app, ui.ctx(), entry) {
        painter.image(
            texture,
            icon_rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }
    let name_x = icon_rect.max.x + SPACE_XS;
    let name_font = text(FONT_BODY);
    let name_color = if selected {
        palette.primary
    } else {
        palette.text
    };
    let name_h = painter
        .layout_no_wrap("Ag".to_string(), name_font.clone(), palette.text)
        .size()
        .y;
    let avail = (rect.max.x - SPACE_SM - name_x).max(0.0);
    let name = crate::shapes::elide_right(&painter, &entry.name, &name_font, avail);
    if entry.comment.is_empty() {
        text_left(&painter, name_x, cy, &name, &name_font, name_color);
    } else {
        let comment_font = text_medium(FONT_DETAIL);
        let comment_h = painter
            .layout_no_wrap("Ag".to_string(), comment_font.clone(), palette.muted)
            .size()
            .y;
        let total = name_h + comment_h;
        let ty = rect.min.y + (rect.height() - total) / 2.0;
        text_left(
            &painter,
            name_x,
            ty + name_h / 2.0,
            &name,
            &name_font,
            name_color,
        );
        let comment = crate::shapes::elide_right(&painter, &entry.comment, &comment_font, avail);
        text_left(
            &painter,
            name_x,
            ty + name_h + comment_h / 2.0,
            &comment,
            &comment_font,
            palette.muted,
        );
    }
}

fn launch_at(app: &mut ShellApp, results: &[DesktopEntry], index: usize) {
    let Some(entry) = results.get(index).cloned() else {
        return;
    };
    if let Some(launcher) = &mut app.launcher_index {
        launcher.record_launch(&entry.id);
    }
    app.launcher_save_due = Some(std::time::Instant::now() + Duration::from_millis(500));
    app.launcher_open = false;
    if let Err(error) = zerodyne_core::desktop::launch(&entry) {
        eprintln!("zerodyne: launch {} failed: {error}", entry.name);
    }
}

fn icon_texture(
    app: &mut ShellApp,
    ctx: &egui::Context,
    entry: &DesktopEntry,
) -> Option<TextureId> {
    let key = format!("{}|{}", entry.id, entry.icon);
    if let Some(handle) = app.icon_textures.get(&key) {
        return Some(handle.id());
    }
    let path = zerodyne_core::desktop::resolve_icon(&entry.icon)?;
    let handle = load_icon_texture(ctx, &path, &key)?;
    app.icon_textures.insert(key, handle.clone());
    Some(handle.id())
}

pub(crate) fn load_icon_texture(
    ctx: &egui::Context,
    path: &std::path::Path,
    name: &str,
) -> Option<TextureHandle> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if ext == "svg" {
        let svg = std::fs::read_to_string(path).ok()?;
        return rasterize_svg(ctx, &svg, 128, name);
    }
    let img = image::ImageReader::open(path).ok()?.decode().ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Some(ctx.load_texture(name, image, crate::shell::widgets::smooth_options()))
}
