//! Curated MDI icons, rasterized once per (name, pixel size) with
//! resvg and cached as egui textures. Glyphs are white with alpha as
//! coverage, so the painter's tint does the colouring — the runtime
//! equivalent of QML's `AppIcon` + `ColorOverlay`. No system icon
//! theme is ever consulted (AGENTS.md invariant 14).

use std::collections::HashMap;

use egui::{ColorImage, Context, Painter, Pos2, Rect, TextureHandle, TextureId, vec2};

mod generated {
    include!(concat!(env!("OUT_DIR"), "/mdi_icons.rs"));
}

pub use generated::ICON_NAMES;

/// Semantic shell icons as MDI names (the former Nerd Font glyphs of
/// `services/Zerodyne.qml`, re-homed to aperture's curated SVG set).
/// Every name is a literal here so `scripts/fetch-assets.py` embeds
/// exactly the icons referenced in source — nothing more.
pub const WIFI_OFF: &str = "wifi-off";
pub const WIFI_STRENGTH_1: &str = "wifi-strength1";
pub const WIFI_STRENGTH_2: &str = "wifi-strength2";
pub const WIFI_STRENGTH_3: &str = "wifi-strength3";
pub const WIFI_STRENGTH_4: &str = "wifi-strength4";
pub const WIFI_FULL: &str = "wifi";
pub const ETHERNET: &str = "lan-connect";
pub const QR: &str = "qrcode-scan";
pub const FORGET: &str = "link-off";
pub const LOCK: &str = "lock";
pub const BLUETOOTH: &str = "bluetooth";
pub const BLUETOOTH_OFF: &str = "bluetooth-off";
pub const BLUETOOTH_CONNECTED: &str = "bluetooth-connect";
pub const BT_HEADPHONES: &str = "headphones";
pub const BT_PHONE: &str = "cellphone";
pub const BT_MOUSE: &str = "mouse";
pub const BT_SPEAKER: &str = "speaker";
pub const AUDIO_MUTED: &str = "volume-mute";
pub const AUDIO_LOW: &str = "volume-low";
pub const AUDIO_MED: &str = "volume-medium";
pub const AUDIO_HIGH: &str = "volume-high";
pub const AUDIO_HEADPHONES: &str = "headphones";
pub const AUDIO_HEADSET: &str = "headset";
pub const AUDIO_PHONE: &str = "cellphone";
pub const AUDIO_HDMI: &str = "monitor";
pub const AUDIO_CAR: &str = "car";
pub const AUDIO_CAMERA: &str = "camera";
pub const MIC: &str = "microphone";
pub const MIC_OFF: &str = "microphone-off";
pub const POWER_LOGOUT: &str = "logout";
pub const POWER_SHUTDOWN: &str = "power";
pub const POWER_RESTART: &str = "restart";
pub const BATTERY_10: &str = "battery10";
pub const BATTERY_20: &str = "battery20";
pub const BATTERY_30: &str = "battery30";
pub const BATTERY_40: &str = "battery40";
pub const BATTERY_50: &str = "battery50";
pub const BATTERY_60: &str = "battery60";
pub const BATTERY_70: &str = "battery70";
pub const BATTERY_80: &str = "battery80";
pub const BATTERY_90: &str = "battery90";
pub const BATTERY_FULL: &str = "battery";
pub const CHECK: &str = "check";
pub const CLOSE: &str = "close";
pub const CHEVRON_LEFT: &str = "chevron-left";
pub const CHEVRON_RIGHT: &str = "chevron-right";

/// Link state -> wifi/ethernet icon.
///
/// Buckets are appearance-based, not the QML index formula: the old
/// Nerd Font glyphs grow their silhouette with level (idx2 at ~57%
/// looks half-full), while MDI strength glyphs always draw the
/// full outer arc and fill inward — so the same numeric index
/// renders fuller. Buckets choose the glyph whose filled fraction
/// best matches the percentage (57% -> strength2, half-full).
pub fn link_icon(link_type: &str, signal_pct: f32) -> &'static str {
    if link_type == "ethernet" {
        return ETHERNET;
    }
    if link_type != "wifi" {
        return WIFI_OFF;
    }
    let pct = signal_pct.clamp(0.0, 100.0);
    if pct <= 25.0 {
        WIFI_STRENGTH_1
    } else if pct <= 60.0 {
        WIFI_STRENGTH_2
    } else if pct <= 80.0 {
        WIFI_STRENGTH_3
    } else if pct <= 95.0 {
        WIFI_STRENGTH_4
    } else {
        WIFI_FULL
    }
}

/// Bluetooth adapter state -> icon.
pub fn bluetooth_icon(powered: bool, connected: bool) -> &'static str {
    if !powered {
        BLUETOOTH_OFF
    } else if connected {
        BLUETOOTH_CONNECTED
    } else {
        BLUETOOTH
    }
}

/// BlueZ device-class icon name -> glyph. Substring match in
/// specificity order: "headphone" contains "phone", so it comes first.
pub fn bluetooth_device_icon(icon: &str, connected: bool) -> &'static str {
    let name = icon.to_lowercase();
    if name.contains("headset") || name.contains("headphone") {
        BT_HEADPHONES
    } else if name.contains("mouse") {
        BT_MOUSE
    } else if name.contains("speaker") {
        BT_SPEAKER
    } else if name.contains("phone") {
        BT_PHONE
    } else if connected {
        BLUETOOTH_CONNECTED
    } else {
        BLUETOOTH
    }
}

/// Audio sink class + volume -> output icon. Mute short-circuits;
/// thresholds mirror the QML bridge (>=67 high, >=34 medium, >0 low).
pub fn audio_device_icon(cls: &str, volume_pct: f32, muted: bool) -> &'static str {
    if muted {
        return AUDIO_MUTED;
    }
    match cls {
        "headphones" => return AUDIO_HEADPHONES,
        "headset" => return AUDIO_HEADSET,
        "phone" => return AUDIO_PHONE,
        "hdmi" => return AUDIO_HDMI,
        "car" => return AUDIO_CAR,
        _ => {}
    }
    if volume_pct >= 67.0 {
        AUDIO_HIGH
    } else if volume_pct >= 34.0 {
        AUDIO_MED
    } else if volume_pct > 0.0 {
        AUDIO_LOW
    } else {
        AUDIO_MUTED
    }
}

/// Input mute state -> mic icon.
pub fn audio_source_icon(input_muted: bool) -> &'static str {
    if input_muted { MIC_OFF } else { MIC }
}

/// Audio source class -> row icon.
pub fn audio_source_device_icon(cls: &str) -> &'static str {
    match cls {
        "headset" => AUDIO_HEADSET,
        "camera" => AUDIO_CAMERA,
        "phone" => AUDIO_PHONE,
        _ => MIC,
    }
}

/// Load percentage -> battery-art icon (the performance indicator
/// borrows the battery ladder for CPU/RAM/VRAM load).
pub fn perf_battery_icon(pct: f32) -> &'static str {
    if pct >= 100.0 {
        BATTERY_FULL
    } else if pct >= 90.0 {
        BATTERY_90
    } else if pct >= 80.0 {
        BATTERY_80
    } else if pct >= 70.0 {
        BATTERY_70
    } else if pct >= 60.0 {
        BATTERY_60
    } else if pct >= 50.0 {
        BATTERY_50
    } else if pct >= 40.0 {
        BATTERY_40
    } else if pct >= 30.0 {
        BATTERY_30
    } else if pct >= 20.0 {
        BATTERY_20
    } else {
        BATTERY_10
    }
}

#[derive(Default)]
pub struct IconCache {
    /// (name, px) → (texture, bottom-pad fraction of the glyph image:
    /// empty space below the drawn glyph, measured from the raster
    /// alpha — the runtime equivalent of Qt's generated IconMetrics).
    cache: HashMap<(String, u32), Option<(TextureHandle, f32)>>,
}

impl IconCache {
    /// Texture for `name` rasterized at `px` device pixels (square).
    pub fn texture(&mut self, ctx: &Context, name: &str, px: u32) -> Option<TextureId> {
        self.texture_with_pad(ctx, name, px).map(|(id, _)| id)
    }

    fn texture_with_pad(&mut self, ctx: &Context, name: &str, px: u32) -> Option<(TextureId, f32)> {
        let key = (name.to_owned(), px);
        if !self.cache.contains_key(&key) {
            let handle = rasterize(ctx, name, px);
            self.cache.insert(key.clone(), handle);
        }
        self.cache
            .get(&key)
            .and_then(|h| h.as_ref().map(|(handle, pad)| (handle.id(), *pad)))
    }

    /// Paint `name` at `size` points with its glyph bottom aligned
    /// to `baseline_y` (all glyphs in a row share one baseline,
    /// regardless of their internal bottom padding).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_baseline(
        &mut self,
        painter: &Painter,
        ctx: &Context,
        name: &str,
        center_x: f32,
        baseline_y: f32,
        size: f32,
        tint: egui::Color32,
    ) {
        let ppp = ctx.pixels_per_point();
        let px = ((size * ppp * 2.0).ceil() as u32).clamp(16, 1024);
        match self.texture_with_pad(ctx, name, px) {
            Some((id, pad_fraction)) => {
                let bottom = baseline_y + pad_fraction * size;
                let rect = Rect::from_center_size(
                    Pos2::new(center_x, bottom - size / 2.0),
                    vec2(size, size),
                );
                painter.image(
                    id,
                    rect,
                    Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    tint,
                );
            }
            None => {
                let center = Pos2::new(center_x, baseline_y - size / 2.0);
                let rect = Rect::from_center_size(center, vec2(size * 0.7, size * 0.7));
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.0, tint),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }

    /// Paint `name` centred in `rect` at `size` points, tinted.
    pub fn paint(
        &mut self,
        painter: &Painter,
        ctx: &Context,
        name: &str,
        center: egui::Pos2,
        size: f32,
        tint: egui::Color32,
    ) {
        let ppp = ctx.pixels_per_point();
        // Rasterize at 2x display size (QML uses 2x sourceSize too).
        let px = ((size * ppp * 2.0).ceil() as u32).clamp(16, 1024);
        match self.texture(ctx, name, px) {
            Some(id) => {
                let rect = Rect::from_center_size(center, vec2(size, size));
                painter.image(
                    id,
                    rect,
                    Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    tint,
                );
            }
            None => {
                // Missing glyph (should not happen for curated names):
                // a hollow square keeps layout honest while debugging.
                let rect = Rect::from_center_size(center, vec2(size * 0.7, size * 0.7));
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.0, tint),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

fn rasterize(ctx: &Context, name: &str, px: u32) -> Option<(TextureHandle, f32)> {
    let svg = generated::svg_for(name)?;
    let tree = resvg::usvg::Tree::from_str(
        svg,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .ok()?;
    let svg_size = tree.size();
    let (sx, sy) = (px as f32 / svg_size.width(), px as f32 / svg_size.height());
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; egui wants unmultiplied.
    // The glyph is monochrome, so coverage alpha alone carries the
    // shape and RGB can be constant white for tinting.
    let mut pixels = vec![0u8; (px * px * 4) as usize];
    let src = pixmap.data();
    for i in 0..(px * px) as usize {
        pixels[i * 4] = 255;
        pixels[i * 4 + 1] = 255;
        pixels[i * 4 + 2] = 255;
        pixels[i * 4 + 3] = src[i * 4 + 3];
    }
    // Glyph bottom padding: first row from the bottom with coverage.
    let mut glyph_bottom = 0usize;
    'scan: for y in (0..px as usize).rev() {
        for x in 0..px as usize {
            if src[(y * px as usize + x) * 4 + 3] > 8 {
                glyph_bottom = y + 1;
                break 'scan;
            }
        }
    }
    let pad_fraction = (px as usize - glyph_bottom) as f32 / px.max(1) as f32;
    let image = ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &pixels);
    Some((
        ctx.load_texture(name, image, crate::shell::widgets::smooth_options()),
        pad_fraction,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_buckets_match_appearance() {
        assert_eq!(link_icon("wifi", 0.0), WIFI_STRENGTH_1);
        assert_eq!(link_icon("wifi", 25.0), WIFI_STRENGTH_1);
        assert_eq!(link_icon("wifi", 57.0), WIFI_STRENGTH_2);
        assert_eq!(link_icon("wifi", 70.0), WIFI_STRENGTH_3);
        assert_eq!(link_icon("wifi", 90.0), WIFI_STRENGTH_4);
        assert_eq!(link_icon("wifi", 100.0), WIFI_FULL);
        assert_eq!(link_icon("ethernet", 50.0), ETHERNET);
        assert_eq!(link_icon("off", 50.0), WIFI_OFF);
    }
}
