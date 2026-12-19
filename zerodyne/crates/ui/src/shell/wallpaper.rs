//! Wallpaper painting: background fill, two radial primary glows,
//! and the Arch crystal SVG (recoloured by `zerodyne-core`'s
//! `wallpaper-color` op, rasterised here with resvg — the egui
//! equivalent of QML's `VectorImage`, never a bitmap fallback).
//!
//! Glow centres/radius/alphas mirror `Wallpaper.qml`: centres at
//! (0.33W, -0.33H) and (0.67W, 1.33H), radius min(W,H), stops
//! primary@0.25 -> primary@0. egui has no radial-gradient primitive,
//! so each glow is one triangle mesh whose vertex alphas follow the
//! same linear falloff (the GPU interpolates between them).

use egui::epaint::Vertex;
use egui::{Context, Mesh, Painter, Rect, Shape, TextureHandle, Vec2, pos2};

use super::ShellApp;
use crate::color;

/// Peak glow alpha at the gradient centre (QML stop at position 0).
const GLOW_ALPHA: f32 = 0.25;
/// Angular subdivision of the glow mesh.
const GLOW_SEGMENTS: usize = 72;
/// Radial subdivision; colour is exact at every ring vertex, so this
/// only bounds the chord error of the fan approximation.
const GLOW_RINGS: usize = 8;

pub fn paint(app: &mut ShellApp, ui: &egui::Ui, rect: Rect) {
    let painter = ui.painter();
    let palette = app.tokens.palette;
    shapes_fill(painter, rect, palette.background);
    let w = rect.width();
    let h = rect.height();
    let radius = w.min(h);
    paint_glow(
        painter,
        pos2(rect.min.x + 0.33 * w, rect.min.y - 0.33 * h),
        radius,
        palette.primary,
    );
    paint_glow(
        painter,
        pos2(rect.min.x + 0.67 * w, rect.min.y + 1.33 * h),
        radius,
        palette.primary,
    );
    paint_crystal(app, ui.ctx(), painter, rect);
}

fn shapes_fill(painter: &Painter, rect: Rect, color: egui::Color32) {
    crate::shapes::fill_rect(painter, rect, color);
}

fn paint_glow(painter: &Painter, center: egui::Pos2, radius: f32, color: egui::Color32) {
    if radius <= 0.0 {
        return;
    }
    painter.add(Shape::mesh(glow_mesh(center, radius, color)));
}

/// One radial-gradient disc as a triangle fan: a centre vertex plus
/// concentric rings, vertex alpha `GLOW_ALPHA * (1 - r / radius)`.
/// A single interpolation pass (no stacked translucency), so the
/// effective alpha is the QML gradient's at every radius.
fn glow_mesh(center: egui::Pos2, radius: f32, color: egui::Color32) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.vertices.push(Vertex::untextured(
        center,
        color::with_alpha(color, GLOW_ALPHA),
    ));
    for ring in 1..=GLOW_RINGS {
        let frac = ring as f32 / GLOW_RINGS as f32;
        let ring_color = color::with_alpha(color, GLOW_ALPHA * (1.0 - frac));
        for segment in 0..GLOW_SEGMENTS {
            let angle = 2.0 * std::f32::consts::PI * segment as f32 / GLOW_SEGMENTS as f32;
            let offset = Vec2::new(angle.cos(), angle.sin()) * (radius * frac);
            mesh.vertices
                .push(Vertex::untextured(center + offset, ring_color));
        }
    }
    let ring_start = |ring: usize| -> u32 { (1 + (ring - 1) * GLOW_SEGMENTS) as u32 };
    let next = |segment: usize| ((segment + 1) % GLOW_SEGMENTS) as u32;
    // Centre fan into the first ring.
    for segment in 0..GLOW_SEGMENTS {
        let a = ring_start(1) + segment as u32;
        let b = ring_start(1) + next(segment);
        mesh.indices.extend([0, a, b]);
    }
    // Quads between consecutive rings.
    for ring in 1..GLOW_RINGS {
        let inner = ring_start(ring);
        let outer = ring_start(ring + 1);
        for segment in 0..GLOW_SEGMENTS {
            let s = segment as u32;
            let n = next(segment);
            mesh.indices.extend([
                inner + s,
                outer + s,
                outer + n,
                inner + s,
                outer + n,
                inner + n,
            ]);
        }
    }
    mesh
}

fn paint_crystal(app: &mut ShellApp, ctx: &Context, painter: &Painter, rect: Rect) {
    if app.wallpaper_svg.is_none() {
        return;
    }
    let side = rect.width().min(rect.height()) / 3.0;
    if side <= 0.0 {
        return;
    }
    let ppp = ctx.pixels_per_point();
    let px = ((side * ppp * 2.0).ceil() as u32).clamp(16, 2048);
    let Some(texture) = crystal_texture(app, ctx, px) else {
        return;
    };
    let crystal_rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    painter.image(
        texture.id(),
        crystal_rect,
        Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

/// Rasterize the recoloured crystal SVG at `px` device pixels.
fn rasterize_crystal(ctx: &Context, svg: &str, px: u32) -> Option<TextureHandle> {
    crate::shell::widgets::rasterize_svg(ctx, svg, px, "arch-crystal")
}

/// Shared crystal texture (wallpaper + lock backdrop), cached per
/// pixel size; invalidated when a new SVG arrives (`ShellApp`).
pub fn crystal_texture(app: &mut ShellApp, ctx: &Context, px: u32) -> Option<TextureHandle> {
    let svg = app.wallpaper_svg.clone()?;
    match &app.wallpaper_texture {
        Some((cached_px, handle)) if *cached_px == px => Some(handle.clone()),
        _ => {
            let handle = rasterize_crystal(ctx, &svg, px)?;
            app.wallpaper_texture = Some((px, handle.clone()));
            Some(handle)
        }
    }
}
