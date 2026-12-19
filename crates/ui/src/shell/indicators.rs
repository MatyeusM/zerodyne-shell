//! Bar indicators: audio, connectivity, performance, power.
//! Segment geometry/paint mirrors the QML modules; interactions are
//! routed to `ShellApp` exec requests (single-flight) and panel
//! toggles. Wheel stepping on the audio zones accumulates fractional
//! notches in `ShellApp` exactly like the QML `angleDelta` counters.

use egui::{PointerButton, Rect, Sense, Ui, pos2, vec2};

use super::ShellApp;
use super::bar::{BAR_HEIGHT, CHAMFER_CUT};
use super::border::{CornerCuts, Sides, fill_panel, panel_border};
use super::widgets::{icon, text_left};
use crate::icons;
use crate::shapes;
use crate::theme::{BAR_INDICATOR_WIDTH, FONT_SM, SPACE_SM, SPACE_XS, mono};

/// Bar glyph paint size: nominal QML box is 20px, but the old font
/// Icon ink-normalised to ~72%; MDI at 16px matches the old optics
/// (BT/WLAN symbols verified against QML screenshots).
const ICON_SIZE: f32 = 16.0;

/// Sum MouseWheel deltas (in notches) seen this frame by `ui`.
fn wheel_notches(ui: &Ui) -> f32 {
    ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::MouseWheel { delta, unit, .. } => Some(match unit {
                    egui::MouseWheelUnit::Line => -delta.y,
                    egui::MouseWheelUnit::Point => -delta.y / 40.0,
                    egui::MouseWheelUnit::Page => -delta.y,
                }),
                _ => None,
            })
            .sum()
    })
}

fn exec_audio_bar(app: &mut ShellApp, op: &str, arg: &str) {
    app.request_exec(
        super::worker::ExecTag::AudioBarAfterPoll,
        op,
        &[arg.to_string()],
    );
}

/// Audio segment (left of the clock, tucked under its BL chamfer).
pub fn paint_audio(app: &mut ShellApp, ui: &mut Ui, clock_rect: Rect, bar: Rect) -> Rect {
    let palette = app.tokens.palette;
    let right_edge = clock_rect.min.x + CHAMFER_CUT;
    let segment = Rect::from_min_size(
        pos2(right_edge - BAR_INDICATOR_WIDTH, bar.min.y),
        vec2(BAR_INDICATOR_WIDTH, BAR_HEIGHT),
    );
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
    app.bar_rects.audio = segment;

    let painter = ui.painter().clone();
    let audio = app.audio.clone();
    let connected = audio.as_ref().is_some_and(|a| a.connected());
    let volume_pct = audio.as_ref().map(|a| a.volume_pct).unwrap_or(0);
    let out_muted = !connected || audio.as_ref().is_some_and(|a| a.muted);
    let sink_class = audio
        .as_ref()
        .map(|a| a.sink.class.as_str())
        .unwrap_or("other")
        .to_string();
    let sink_bt = audio.as_ref().is_some_and(|a| a.sink.bluetooth);
    let source_present = audio.as_ref().is_some_and(|a| a.source_present());
    let input_muted = !connected || audio.as_ref().is_none_or(|a| a.input_muted_qml());

    // Zones first (interacts under the painted content): the mic
    // zone starts at the painted mic glyph's box left edge (QML
    // sized its zone as rowRight + iconSize from the right edge,
    // which only aligns when the centred group fills the inner
    // width; deriving it from the actual layout keeps the glyph
    // fully clickable at any percentage width).
    let pct_text = if connected {
        format!("{volume_pct}%")
    } else {
        "--".to_string()
    };
    let pct_font = mono(FONT_SM);
    let pct_w = shapes::text_width(&painter, &pct_text, &pct_font);
    let mut group_w = pct_w + SPACE_XS + ICON_SIZE + SPACE_XS + ICON_SIZE;
    if sink_bt {
        group_w += ICON_SIZE - 2.0; // badge overlaps the device glyph by 2px
    }
    let inner_x = segment.min.x + 2.0 * SPACE_SM;
    let inner_w = BAR_INDICATOR_WIDTH - 4.0 * SPACE_SM;
    let group_x = inner_x + (inner_w - group_w) / 2.0;
    let mic_box_left = group_x
        + pct_w
        + SPACE_XS
        + ICON_SIZE
        + if sink_bt { ICON_SIZE - 2.0 } else { 0.0 }
        + SPACE_XS;
    let mic_zone = Rect::from_min_size(
        pos2(mic_box_left, segment.min.y),
        vec2(segment.max.x - mic_box_left, BAR_HEIGHT),
    );
    let out_zone = Rect::from_min_size(segment.min, vec2(mic_box_left - segment.min.x, BAR_HEIGHT));
    let out_resp = ui
        .interact(out_zone, egui::Id::unique("audio-out-zone"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mic_resp = ui
        .interact(mic_zone, egui::Id::unique("audio-mic-zone"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let out_hover = out_resp.hovered();
    let mic_hover = mic_resp.hovered();
    let (out_clicked, out_mid, out_right) = (
        out_resp.clicked_by(PointerButton::Primary),
        out_resp.clicked_by(PointerButton::Middle),
        out_resp.clicked_by(PointerButton::Secondary),
    );
    let (mic_primary, mic_mid, mic_secondary) = (
        mic_resp.clicked_by(PointerButton::Primary),
        mic_resp.clicked_by(PointerButton::Middle),
        mic_resp.clicked_by(PointerButton::Secondary),
    );

    // Wheel accumulators (120 units per notch, as in QML).
    if out_hover {
        app.wheel_acc_out += wheel_notches(ui) * 120.0;
        let steps = (app.wheel_acc_out / 120.0).trunc();
        if steps != 0.0 {
            app.wheel_acc_out -= steps * 120.0;
            exec_audio_bar(app, "audio-volume", &format!("{:+}", steps as i32 * 5));
        }
    }
    if mic_hover {
        app.wheel_acc_mic += wheel_notches(ui) * 120.0;
        let steps = (app.wheel_acc_mic / 120.0).trunc();
        if steps != 0.0 {
            app.wheel_acc_mic -= steps * 120.0;
            exec_audio_bar(app, "audio-input-mute", &format!("{:+}", steps as i32 * 5));
        }
    }

    if out_mid {
        exec_audio_bar(app, "audio-volume", "mute-toggle");
    }
    if out_right {
        exec_audio_bar(app, "audio-input-mute", "toggle");
    }
    if mic_primary || mic_secondary {
        exec_audio_bar(app, "audio-input-mute", "toggle");
    }
    if mic_mid {
        exec_audio_bar(app, "audio-volume", "mute-toggle");
    }
    if out_clicked {
        app.open_audio = !app.open_audio;
    }

    // Content: centred group inside 24px insets (layout computed
    // above for the click zones).
    let mut x = group_x;
    let cy = segment.center().y;

    let out_color = if out_muted {
        palette.muted
    } else if out_hover {
        palette.secondary
    } else {
        palette.text
    };
    let pct_color = if out_muted { palette.muted } else { out_color };
    text_left(&painter, x, cy, &pct_text, &pct_font, pct_color);
    x += pct_w + SPACE_XS;

    // out_muted already folds in "disconnected", matching the QML
    // audioDeviceGlyph(cls, pct, outMuted) call (mute short-circuits).
    let device_icon_name = icons::audio_device_icon(&sink_class, volume_pct as f32, out_muted);
    icon(
        app,
        &painter,
        device_icon_name,
        pos2(x + ICON_SIZE / 2.0, cy),
        ICON_SIZE,
        out_color,
    );
    x += ICON_SIZE;
    if sink_bt {
        x -= 2.0;
        icon(
            app,
            &painter,
            icons::BLUETOOTH,
            pos2(x + ICON_SIZE / 2.0, cy),
            ICON_SIZE,
            out_color,
        );
        x += ICON_SIZE;
    }
    x += SPACE_XS;
    let mic_color = if !source_present || input_muted {
        palette.muted
    } else if mic_hover {
        palette.secondary
    } else {
        palette.text
    };
    let mic_icon = icons::audio_source_icon(input_muted);
    icon(
        app,
        &painter,
        mic_icon,
        pos2(x + ICON_SIZE / 2.0, cy),
        ICON_SIZE,
        mic_color,
    );
    segment
}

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
        palette.secondary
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
        palette.secondary
    } else {
        palette.text
    };
    icon(
        app,
        &painter,
        wifi_icon,
        wifi_rect.center(),
        ICON_SIZE,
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
        palette.secondary
    } else if !connected {
        palette.muted
    } else if top_pct >= 90.0 {
        palette.tertiary
    } else if top_pct >= 71.0 {
        palette.secondary
    } else {
        palette.text
    };
    icon(
        app,
        &ui.painter().clone(),
        icons::perf_battery_icon(top_pct),
        segment.center(),
        ICON_SIZE,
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
        palette.secondary
    } else {
        palette.text
    };
    icon(
        app,
        &ui.painter().clone(),
        icons::POWER_SHUTDOWN,
        segment.center(),
        20.0, // bar power glyph runs +4px over the other bar glyphs
        color,
    );
    if resp.clicked() {
        app.open_power = !app.open_power;
    }
    segment
}

/// Tray segment (`Tray.qml`): 32px cells, spacing 8, right inset 12,
/// square surface with bottom-only border. Icons come from the
/// item pixmap when present, else the themed icon name; symbolic
/// icons (name ends `-symbolic`) are tinted Theme.text (QML
/// colourization). Clicks: left activate (or menu when onlyMenu),
/// right menu, middle secondary-activate.
pub fn paint_tray(app: &mut ShellApp, ui: &mut Ui, output: &str) {
    let segment = app.bar_rects.tray;
    if segment.width() <= 0.0 {
        return;
    }
    let palette = app.tokens.palette;
    let painter = ui.painter().clone();
    fill_panel(&painter, segment, CornerCuts::NONE, 0.0, palette.surface);
    let items: Vec<zerodyne_core::tray::TrayItem> = app
        .tray_items
        .iter()
        .filter(|item| item.status != "Passive")
        .cloned()
        .collect();
    let origin = app
        .hypr
        .monitors
        .iter()
        .find(|m| m.name == output)
        .map(|m| (m.x as i32, m.y as i32))
        .unwrap_or((0, 0));
    for (index, item) in items.iter().enumerate() {
        let cell = Rect::from_min_size(
            pos2(
                segment.min.x + index as f32 * (32.0 + SPACE_XS),
                segment.min.y,
            ),
            vec2(32.0, BAR_HEIGHT),
        );
        let resp = ui
            .interact(
                cell,
                egui::Id::unique(("tray-item", item.bus_name.as_str(), item.path.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            crate::shapes::fill_rect(&painter, cell, palette.alt_surface);
        }
        paint_tray_icon(app, ui, cell.center(), item);
        let gx = origin.0 + cell.center().x as i32;
        let gy = origin.1 + cell.center().y as i32;
        if resp.clicked_by(PointerButton::Middle) {
            if let Some(handle) = &app.tray_handle {
                handle.secondary_activate(&item.bus_name, &item.path, gx, gy);
            }
        } else if resp.clicked_by(PointerButton::Secondary) {
            app.toggle_tray_menu(item);
        } else if resp.clicked_by(PointerButton::Primary) {
            if item.only_menu {
                app.toggle_tray_menu(item);
            } else {
                // Activating an item is an outside-the-card click:
                // close any open tray menu first.
                if app.tray_menu_open {
                    app.tray_menu_open = false;
                    app.tray_menu = None;
                }
                if let Some(handle) = &app.tray_handle {
                    handle.activate(&item.bus_name, &item.path, gx, gy);
                }
            }
        }
        if !item.tooltip.is_empty() && resp.hovered() {
            resp.clone().on_hover_text(item.tooltip.clone());
        }
    }
    // Border last (QML Border overlays the cells): the bottom ring
    // must stay continuous over cell hover fills.
    panel_border(
        &painter,
        segment,
        CornerCuts::NONE,
        0.0,
        2.0,
        Sides::BOTTOM_ONLY,
        palette.primary,
    );
}

fn paint_tray_icon(
    app: &mut ShellApp,
    ui: &Ui,
    center: egui::Pos2,
    item: &zerodyne_core::tray::TrayItem,
) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    // NeedsAttention items (e.g. Discord mentions) show their
    // attention icon (badge included), falling back to the normal one.
    let needs_attention = item.status == "NeedsAttention";
    let pixmap = if needs_attention {
        item.attention_pixmap.as_ref().or(item.icon_pixmap.as_ref())
    } else {
        item.icon_pixmap.as_ref()
    };
    let icon_name = if needs_attention && !item.attention_name.is_empty() {
        item.attention_name.as_str()
    } else {
        item.icon_name.as_str()
    };
    let symbolic = icon_name.ends_with("-symbolic");
    let tint = if symbolic {
        palette.text
    } else {
        egui::Color32::WHITE
    };
    let rect = Rect::from_center_size(center, vec2(20.0, 20.0));
    if let Some((w, h, data)) = pixmap
        && *w > 0
        && *h > 0
        && data.len() >= (*w as usize) * (*h as usize) * 4
        && let Some(texture) = pixmap_texture(
            app,
            ui.ctx(),
            item,
            if item.status == "NeedsAttention" && item.attention_pixmap.is_some() {
                "attention"
            } else {
                "icon"
            },
            *w,
            *h,
            data,
        )
    {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
        return;
    }
    if !icon_name.is_empty()
        && let Some(texture) = themed_texture(app, ui.ctx(), icon_name)
    {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

fn pixmap_texture(
    app: &mut ShellApp,
    ctx: &egui::Context,
    item: &zerodyne_core::tray::TrayItem,
    kind: &str,
    width: i32,
    height: i32,
    data: &[u8],
) -> Option<egui::TextureId> {
    // Keyed by content hash: pixmaps change in place (Discord's
    // mention badge appears/clears at the same size), and the
    // normal vs attention pixmaps must never share an entry.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let key = format!(
        "traypix:{kind}:{}:{}:{}x{}:{hash:016x}",
        item.bus_name, item.path, width, height
    );
    let prefix = format!("traypix:{kind}:{}:{}:", item.bus_name, item.path);
    app.icon_textures
        .retain(|existing, _| !existing.starts_with(&prefix));
    if let Some(handle) = app.icon_textures.get(&key) {
        return Some(handle.id());
    }
    // SNI pixmaps are big-endian ARGB32, straight alpha (spec +
    // quickshell's dbus_item_types.cpp byte-swap): wire bytes are
    // [A, R, G, B] per pixel. (The old BGRA+unmultiply guess turned
    // Discord's red badge into a white/grey square.)
    let (w, h) = (width as usize, height as usize);
    let mut pixels = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let (a, r, g, b) = (
            data[i * 4],
            data[i * 4 + 1],
            data[i * 4 + 2],
            data[i * 4 + 3],
        );
        pixels[i * 4] = r;
        pixels[i * 4 + 1] = g;
        pixels[i * 4 + 2] = b;
        pixels[i * 4 + 3] = a;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
    let handle = ctx.load_texture(&key, image, crate::shell::widgets::smooth_options());
    app.icon_textures.insert(key, handle.clone());
    Some(handle.id())
}

fn themed_texture(app: &mut ShellApp, ctx: &egui::Context, name: &str) -> Option<egui::TextureId> {
    let stem = name.rsplit('/').next().unwrap_or(name);
    let key = format!("trayname:{stem}");
    if let Some(handle) = app.icon_textures.get(&key) {
        return Some(handle.id());
    }
    let path = zerodyne_core::desktop::resolve_icon(name)?;
    let handle = crate::shell::panels::launcher::load_icon_texture(ctx, &path, &key)?;
    app.icon_textures.insert(key, handle.clone());
    Some(handle.id())
}
