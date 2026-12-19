//! Panel fill + border painting, mirroring QML `ui/Container.qml` +
//! `ui/Border.qml` + `style/Chamfer.qml`:
//!
//! * Fill cuts each chamfered corner by `cut` along both edges.
//! * The border ring supports per-side omission and per-corner
//!   chamfers; edges stop short by the cut next to a chamfered
//!   corner, and the diagonal stroke is drawn only when both
//!   adjoining sides are shown. The stroke sits *inside* the rect
//!   (QML semantics) so adjacent bar segments join exactly.
//! * egui line segments have square caps (QML used round-capped
//!   ShapePaths); endpoints sit on the centreline, so the
//!   difference is sub-pixel at the shell's 2px widths.

use egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::shapes::{self, Cuts};

/// Per-corner chamfer switches (QML naming/order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CornerCuts {
    pub tl: bool,
    pub tr: bool,
    pub bl: bool,
    pub br: bool,
}

impl CornerCuts {
    pub const NONE: Self = Self {
        tl: false,
        tr: false,
        bl: false,
        br: false,
    };
    pub const BR: Self = Self {
        tl: false,
        tr: false,
        bl: false,
        br: true,
    };
    pub const BL: Self = Self {
        tl: false,
        tr: false,
        bl: true,
        br: false,
    };
    pub const BOTTOM: Self = Self {
        tl: false,
        tr: false,
        bl: true,
        br: true,
    };
    pub const TL_BR: Self = Self {
        tl: true,
        tr: false,
        bl: false,
        br: true,
    };
    pub const TR_BL: Self = Self {
        tl: false,
        tr: true,
        bl: true,
        br: false,
    };

    fn to_cuts(self, size: f32) -> Cuts {
        let pick = |on: bool| if on { size } else { 0.0 };
        Cuts {
            tl: pick(self.tl),
            tr: pick(self.tr),
            br: pick(self.br),
            bl: pick(self.bl),
        }
    }
}

/// Which ring edges are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sides {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl Sides {
    pub const ALL: Self = Self {
        top: true,
        right: true,
        bottom: true,
        left: true,
    };
    pub const NO_TOP: Self = Self {
        top: false,
        ..Self::ALL
    };
    pub const NO_TOP_LEFT: Self = Self {
        top: false,
        left: false,
        ..Self::ALL
    };
    pub const NO_TOP_RIGHT: Self = Self {
        top: false,
        right: false,
        ..Self::ALL
    };
    pub const BOTTOM_ONLY: Self = Self {
        top: false,
        right: false,
        bottom: true,
        left: false,
    };
}

/// Fill `rect` with chamfered corners (the `Container` background).
pub fn fill_panel(painter: &Painter, rect: Rect, cuts: CornerCuts, cut: f32, fill: Color32) {
    shapes::fill_chamfer(painter, rect, cuts.to_cuts(cut), fill);
}

/// Stroke the (possibly partial) chamfered ring (the `Border` overlay).
///
/// QML semantics: the stroke occupies the *inside* of the rect
/// (bottom edge = lowest `width` pixels), so neighbouring bar
/// segments that touch at a point join their bottom borders
/// exactly. (A centred stroke misaligns junctions by `width`.)
/// Edges are filled rects stopped short by chamfer insets;
/// diagonals use the `Chamfer.diagonal` centreline endpoints.
pub fn panel_border(
    painter: &Painter,
    rect: Rect,
    cuts: CornerCuts,
    cut: f32,
    width: f32,
    sides: Sides,
    color: Color32,
) {
    if width <= 0.0 || color.a() == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let half = width / 2.0;
    let x0 = rect.min.x;
    let y0 = rect.min.y;
    let x1 = rect.max.x;
    let y1 = rect.max.y;
    let w = rect.width();
    let h = rect.height();
    let size = cut.clamp(0.0, w.min(h) / 2.0);
    let inset = |chamfered: bool| if chamfered { size } else { 0.0 };
    if sides.top {
        shapes::fill_rect(
            painter,
            Rect::from_min_size(
                pos2(x0 + inset(cuts.tl), y0),
                vec2(w - inset(cuts.tl) - inset(cuts.tr), width),
            ),
            color,
        );
    }
    if sides.bottom {
        shapes::fill_rect(
            painter,
            Rect::from_min_size(
                pos2(x0 + inset(cuts.bl), y1 - width),
                vec2(w - inset(cuts.bl) - inset(cuts.br), width),
            ),
            color,
        );
    }
    if sides.left {
        shapes::fill_rect(
            painter,
            Rect::from_min_size(
                pos2(x0, y0 + inset(cuts.tl)),
                vec2(width, h - inset(cuts.tl) - inset(cuts.bl)),
            ),
            color,
        );
    }
    if sides.right {
        shapes::fill_rect(
            painter,
            Rect::from_min_size(
                pos2(x1 - width, y0 + inset(cuts.tr)),
                vec2(width, h - inset(cuts.tr) - inset(cuts.br)),
            ),
            color,
        );
    }
    // Diagonals: centreline endpoints per Chamfer.diagonal().
    let stroke = Stroke::new(width, color);
    let seg = |a: Pos2, b: Pos2| painter.line_segment([a, b], stroke);
    if cuts.tl && sides.top && sides.left {
        seg(pos2(x0 + size, y0 + half), pos2(x0 + half, y0 + size));
    }
    if cuts.tr && sides.top && sides.right {
        seg(pos2(x1 - size, y0 + half), pos2(x1 - half, y0 + size));
    }
    if cuts.br && sides.bottom && sides.right {
        seg(pos2(x1 - size, y1 - half), pos2(x1 - half, y1 - size));
    }
    if cuts.bl && sides.bottom && sides.left {
        seg(pos2(x0 + size, y1 - half), pos2(x0 + half, y1 - size));
    }
}

/// The standard shell panel recipe: chamfered fill + ring.
pub fn panel(
    painter: &Painter,
    rect: Rect,
    cuts: CornerCuts,
    cut: f32,
    fill: Color32,
    border_width: f32,
    border_color: Color32,
) {
    fill_panel(painter, rect, cuts, cut, fill);
    panel_border(
        painter,
        rect,
        cuts,
        cut,
        border_width,
        Sides::ALL,
        border_color,
    );
}
