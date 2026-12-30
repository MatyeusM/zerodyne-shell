use super::*;
use zerodyne_ui::shell::bar::BAR_HEIGHT;

const TOOLTIP_HEIGHT: u32 = 32;

pub(super) fn layer_for(kind: SurfaceKind) -> Layer {
    match kind {
        SurfaceKind::Wallpaper => Layer::Background,
        SurfaceKind::Bar => Layer::Top,
        SurfaceKind::PerfTooltip
        | SurfaceKind::Panels
        | SurfaceKind::Launcher
        | SurfaceKind::Toasts => Layer::Overlay,
        SurfaceKind::LockMain | SurfaceKind::LockDark => Layer::Overlay,
    }
}

pub(super) fn namespace_for(kind: SurfaceKind) -> &'static str {
    match kind {
        SurfaceKind::Wallpaper => "zerodyne-wallpaper",
        SurfaceKind::Bar => "zerodyne-bar",
        SurfaceKind::PerfTooltip => "zerodyne-perf-tooltip",
        SurfaceKind::Panels => "zerodyne-panels",
        SurfaceKind::Launcher => "zerodyne-launcher",
        SurfaceKind::Toasts => "zerodyne-toasts",
        SurfaceKind::LockMain | SurfaceKind::LockDark => "zerodyne-lock",
    }
}

pub(super) fn configure_layer(kind: SurfaceKind, layer: &LayerSurface) {
    match kind {
        SurfaceKind::Wallpaper => {
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            // -1: stretch to the anchored edges instead of being
            // moved into the usable area below the bar's exclusive
            // zone (the protocol's wallpaper/lock-screen case), so
            // the gradient runs unbroken under the transparent bar.
            layer.set_exclusive_zone(-1);
            layer.set_size(0, 0);
        }
        SurfaceKind::Bar => {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(32);
            layer.set_size(0, 32);
        }
        SurfaceKind::PerfTooltip => {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_margin(BAR_HEIGHT as i32 + 4, 0, 0, 0);
            layer.set_size(0, TOOLTIP_HEIGHT);
        }
        // Fullscreen overlays: exclusive zone -1 like the QML
        // `ExclusionMode.Ignore` surfaces, so they cover the whole
        // output (scrims dim the bar too) and paint coordinates are
        // true screen coordinates (PANEL_TOP = 40 from the top).
        SurfaceKind::Panels => {
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            layer.set_exclusive_zone(-1);
            layer.set_size(0, 0);
        }
        SurfaceKind::Launcher => {
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            layer.set_exclusive_zone(-1);
            layer.set_size(0, 0);
        }
        SurfaceKind::Toasts => {
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_size(0, 0);
        }
        SurfaceKind::LockMain | SurfaceKind::LockDark => {}
    }
}

pub(super) fn initial_size(kind: SurfaceKind, output: Option<&OutputSnap>) -> (u32, u32) {
    let (ow, oh) = output.map(|o| o.logical_size).unwrap_or((0, 0));
    match kind {
        SurfaceKind::Bar => (ow, BAR_HEIGHT as u32),
        SurfaceKind::PerfTooltip => (ow.max(1), TOOLTIP_HEIGHT),
        _ => (ow.max(1), oh.max(1)),
    }
}

/// Panels input region: everything below the 32px bar strip.
/// The fullscreen Overlay surface otherwise swallows clicks bound
/// for the bar (its scrim just closes the open panel), making it
/// impossible to switch directly from one tray menu/panel to
/// another. Paint is unaffected (scrims still cover the bar).
pub(super) fn panels_input_rects(size: (u32, u32)) -> Vec<(i32, i32, i32, i32)> {
    const BAR_H: i32 = 32;
    let (w, h) = (size.0 as i32, size.1 as i32);
    if w <= 0 || h <= BAR_H {
        Vec::new()
    } else {
        vec![(0, BAR_H, w, h - BAR_H)]
    }
}

pub(super) fn set_input_region_rects(
    backend: &Backend,
    _qh: &QueueHandle<Backend>,
    surface: &wl_surface::WlSurface,
    rects: &[(i32, i32, i32, i32)],
) {
    use smithay_client_toolkit::compositor::Region;
    let Ok(region) = Region::new(&backend.compositor) else {
        return;
    };
    for &(x, y, w, h) in rects {
        region.add(x, y, w, h);
    }
    surface.set_input_region(Some(region.wl_region()));
    // Region drops (destroys the wl_region) at end of scope; the
    // compositor copies the rects on set_input_region.
}
