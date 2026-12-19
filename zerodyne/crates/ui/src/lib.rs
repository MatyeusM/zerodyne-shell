//! egui painting crate for the zerodyne shell.
//!
//! Backend-agnostic by construction: everything here paints against
//! an egui `Context`/`Ui`/`Painter` and never touches a windowing
//! system. The shell binary supplies layer-shell surfaces; Aperture
//! supplies eframe windows. This is the crate intended to become the
//! shared UI element library between the two (theme tokens, Oklch
//! colour mixing, chamfered shapes, MDI icons, fonts, animation, and
//! the shell's views/widgets).
//!
//! Layering mirrors Aperture: views never call `std::fs`/`std::process`
//! directly — slow work runs on worker threads in the shell binary /
//! `zerodyne-core` and arrives here as plain state.

pub mod anim;
pub mod color;
pub mod fonts;
pub mod icons;
pub mod shapes;
pub mod shell;
pub mod theme;
