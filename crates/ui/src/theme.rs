//! Design tokens: the QML `style/` singletons (`Theme`, `Spacing`,
//! `Sizing`, `Typography`) as constants, plus the egui `Visuals` push
//! for stock widgets. Colour *mixing* stays in Oklch (`color.rs`);
//! tokens are endpoints only.
//!
//! This crate is deliberately backend-agnostic (painting against an
//! egui `Context` only) so it can later be extracted into the shared
//! UI library with Aperture, whose `Tokens`/`Palette` shape this
//! mirrors. Shell-specific additions over Aperture's palette:
//! `warning` (high load) and `tertiary` (danger/loss).

use egui::{Color32, Context, CornerRadius, FontFamily, FontId, Stroke, Visuals};

use crate::color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color32,
    pub surface: Color32,
    pub alt_surface: Color32,
    pub primary: Color32,
    pub warning: Color32,
    pub tertiary: Color32,
    pub text: Color32,
    pub muted: Color32,
}

impl Palette {
    /// The primary accent doubles as the hover foreground.
    pub fn shell() -> Self {
        Self {
            background: Color32::from_rgb(0x02, 0x03, 0x07),
            surface: Color32::from_rgb(0x09, 0x0B, 0x12),
            alt_surface: Color32::from_rgb(0x13, 0x16, 0x1D),
            primary: Color32::from_rgb(0x2B, 0xFD, 0xF4),
            warning: Color32::from_rgb(0xE7, 0xE8, 0x24),
            tertiary: Color32::from_rgb(0x9C, 0x11, 0x3F),
            text: Color32::from_rgb(0xDA, 0xDE, 0xE8),
            muted: Color32::from_rgb(0x8B, 0x8F, 0x99),
        }
    }

    /// `Theme.alpha(color, opacity)` from QML.
    pub fn alpha(&self, color: Color32, opacity: f32) -> Color32 {
        color::with_alpha(color, opacity)
    }
}

/// Font family names registered by `fonts.rs`.
pub const F_REGULAR: &str = "rajdhani";
pub const F_MEDIUM: &str = "rajdhani-medium";
pub const F_SEMIBOLD: &str = "rajdhani-semibold";
pub const F_BOLD: &str = "rajdhani-bold";
pub fn font(size: f32, family: &str) -> FontId {
    FontId::new(size, FontFamily::Name(family.into()))
}

/// QML `Typography.display()` default: Rajdhani Bold (most call sites
/// override size only, keeping the Bold weight).
pub fn text(size: f32) -> FontId {
    font(size, F_BOLD)
}

pub fn text_regular(size: f32) -> FontId {
    font(size, F_REGULAR)
}

pub fn text_medium(size: f32) -> FontId {
    font(size, F_MEDIUM)
}

pub fn text_semibold(size: f32) -> FontId {
    font(size, F_SEMIBOLD)
}

// Rajdhani hierarchy. Keep measurements and paint on the same role.
pub const FONT_DETAIL: f32 = 14.0;
pub const FONT_BODY: f32 = 16.0;
pub const FONT_HEADING: f32 = 18.0;

// SVG boxes include their viewBox padding. A 22 point MDI glyph
// typically has 18 points of ink alongside an 18 point heading.
pub const ICON_ACTION: f32 = 20.0;
pub const ICON_DEVICE: f32 = 22.0;
pub const ICON_HEADER: f32 = 28.0;
pub const ICON_APP: f32 = 32.0;
pub const ICON_POWER: f32 = 48.0;
pub const ROW_SINGLE: f32 = 32.0;
pub const ROW_DOUBLE: f32 = 48.0;

// Spacing scale (`Spacing.qml`).
pub const SPACE_XXS: f32 = 4.0;
pub const SPACE_XS: f32 = 8.0;
pub const SPACE_SM: f32 = 12.0;
pub const SPACE_MD: f32 = 16.0;
pub const SPACE_LG: f32 = 32.0;
pub const SPACE_XL: f32 = 48.0;
pub const SPACE_XXL: f32 = 64.0;

// Sizing scale (`Sizing.qml`).
pub const SIZE_XXXS: f32 = 256.0;
pub const SIZE_XXS: f32 = 288.0;
pub const SIZE_XS: f32 = 320.0;
pub const SIZE_SM: f32 = 384.0;
pub const SIZE_MD: f32 = 448.0;
pub const SIZE_LG: f32 = 512.0;
pub const SIZE_XL: f32 = 576.0;
pub const SIZE_XXL: f32 = 672.0;
/// Width shared by the audio/connectivity bar indicators so the clock
/// stays centred between equal arms.
pub const BAR_INDICATOR_WIDTH: f32 = 160.0;

// Lock header sizes (`Typography.qml` lock*): fitted from the shipped
// font files' advance widths so day/date lines match the clock width.
pub const LOCK_DATE: f32 = 48.0;
pub const LOCK_DAY: f32 = 50.0;
pub const LOCK_TIME: f32 = 107.16;
pub const LOCK_HEADER_WIDTH: f32 = 5.28 * LOCK_DATE;

#[derive(Debug, Clone)]
pub struct Tokens {
    pub palette: Palette,
    pub animations: bool,
}

impl Tokens {
    pub fn shell(animations: bool) -> Self {
        Self {
            palette: Palette::shell(),
            animations,
        }
    }

    /// Animation duration in ms, or 0 when motion is off
    /// (`Theme.duration()` in the old QML bridge).
    pub fn duration(&self, ms: u32) -> std::time::Duration {
        if self.animations {
            std::time::Duration::from_millis(ms as u64)
        } else {
            std::time::Duration::ZERO
        }
    }

    /// Hover fill: transparent -> alt_surface, mixed in Oklch at the
    /// hover factor `f` (Aperture's `hover_fill`, shell colours).
    pub fn hover_fill(&self, f: f32) -> Color32 {
        color::mix(Color32::TRANSPARENT, self.palette.alt_surface, f)
    }

    /// Push the palette into egui's visuals so stock widgets we still
    /// use (TextEdit, ScrollArea) blend in. Our own chrome paints
    /// directly with `shapes::chamfer`.
    pub fn apply(&self, ctx: &Context) {
        let p = &self.palette;
        let mut visuals = Visuals::dark();
        visuals.panel_fill = p.background;
        visuals.window_fill = p.surface;
        visuals.extreme_bg_color = p.surface;
        visuals.faint_bg_color = p.surface;
        visuals.text_edit_bg_color = Some(p.alt_surface);
        visuals.selection.bg_fill = p.primary;
        visuals.selection.stroke = Stroke::new(1.0, p.background);
        visuals.hyperlink_color = p.primary;
        visuals.warn_fg_color = p.tertiary;
        visuals.error_fg_color = p.tertiary;
        visuals.override_text_color = Some(p.text);
        let zero = CornerRadius::ZERO;
        visuals.widgets.noninteractive.corner_radius = zero;
        visuals.widgets.inactive.corner_radius = zero;
        visuals.widgets.hovered.corner_radius = zero;
        visuals.widgets.active.corner_radius = zero;
        visuals.widgets.open.corner_radius = zero;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.muted);
        visuals.widgets.inactive.weak_bg_fill = p.surface;
        visuals.widgets.inactive.bg_fill = p.alt_surface;
        visuals.widgets.hovered.bg_fill = color::shade(p.alt_surface, 1.12);
        visuals.widgets.active.bg_fill = color::shade(p.alt_surface, 0.9);
        visuals.window_corner_radius = zero;
        visuals.menu_corner_radius = zero;
        let mut style = (*ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(SPACE_XS, SPACE_XXS);
        style.text_styles.extend([
            (egui::TextStyle::Small, text_medium(FONT_DETAIL)),
            (egui::TextStyle::Body, text_medium(FONT_BODY)),
            (egui::TextStyle::Button, text(FONT_BODY)),
            (egui::TextStyle::Heading, text(FONT_HEADING)),
            (egui::TextStyle::Monospace, text_medium(FONT_BODY)),
        ]);
        style.visuals = visuals;
        ctx.set_global_style(std::sync::Arc::new(style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_palette_keeps_warning_separate_from_accent() {
        let p = Palette::shell();
        assert_eq!(p.background, Color32::from_rgb(0x02, 0x03, 0x07));
        assert_eq!(p.primary, Color32::from_rgb(0x2B, 0xFD, 0xF4));
        assert_eq!(p.warning, Color32::from_rgb(0xE7, 0xE8, 0x24));
        assert_eq!(p.tertiary, Color32::from_rgb(0x9C, 0x11, 0x3F));
        assert_eq!(p.text, Color32::from_rgb(0xDA, 0xDE, 0xE8));
    }

    #[test]
    fn durations_respect_motion_preference() {
        let on = Tokens::shell(true);
        assert_eq!(on.duration(120), std::time::Duration::from_millis(120));
        let off = Tokens::shell(false);
        assert_eq!(off.duration(120), std::time::Duration::ZERO);
    }
}
