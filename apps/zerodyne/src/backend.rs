//! Wayland layer-shell backend: SCTK state machine + manual poll
//! loop driving egui over EGL/glow, one egui `Context` with a
//! viewport per layer surface (shared fonts/textures/icon cache).
//!
//! Surfaces are reconciled every iteration against
//! `ShellApp::desired_surfaces`: wallpaper (Background, per output),
//! bar (Top, exclusive zone 32, migrates off fullscreen outputs),
//! panels/launcher/toasts (Overlay) and session-lock surfaces.

pub mod handlers;
pub mod input;

use std::ffi::c_void;
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{Context as EguiContext, Event, Pos2, RawInput, Rect, Vec2, ViewportId, ViewportInfo};
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::seat::pointer::{
    CursorIcon as SctkCursorIcon, PointerData, ThemedPointer,
};
use smithay_client_toolkit::session_lock::{SessionLock, SessionLockState, SessionLockSurface};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface,
};
use smithay_client_toolkit::shm::Shm;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_surface};
use wayland_client::{Connection, Proxy, QueueHandle};
use zerodyne_core::Core;
use zerodyne_ui::fonts;
use zerodyne_ui::shell::{
    DesiredSurface, LockState, OutputSnap, ShellApp, ShellEvent, SurfaceKind,
};
use zerodyne_ui::theme::Tokens;

use crate::egl::{EglWindow, Gl};
use crate::host::ControlCommand;

static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_signal: i32) {
    EXIT_REQUESTED.store(true, Ordering::Relaxed);
}

#[allow(clippy::fn_to_numeric_cast_any)]
fn install_signals() {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

#[derive(Debug)]
pub enum SurfaceRole {
    Layer(LayerSurface),
    Lock(SessionLockSurface),
}

impl SurfaceRole {
    pub fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            SurfaceRole::Layer(layer) => layer.wl_surface(),
            SurfaceRole::Lock(surface) => surface.wl_surface(),
        }
    }
}

pub struct SurfaceRec {
    pub kind: SurfaceKind,
    pub output: String,
    pub role: SurfaceRole,
    pub viewport_id: ViewportId,
    pub egl: Option<EglWindow>,
    /// Logical size in points (surface-local coordinates).
    pub size: (u32, u32),
    pub scale: i32,
    pub pending: Vec<Event>,
    pub dirty: bool,
    pub configured: bool,
    pub closed: bool,
    pub keyboard_focus: bool,
    pub pointer_inside: bool,
    pub repaint_at: Instant,
    /// Last `ShellApp::generation` this surface rendered.
    pub gen_seen: u64,
}

pub struct Backend {
    pub conn: Connection,
    pub compositor: CompositorState,
    pub layer_shell: Option<LayerShell>,
    pub session_lock_state: SessionLockState,
    lock_reply: Option<crate::host::Reply>,
    pub session_lock: Option<SessionLock>,
    pub registry_state: RegistryState,
    pub seat_state: SeatState,
    pub output_state: OutputState,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub pointer: Option<wl_pointer::WlPointer>,
    pub themed_pointer: Option<ThemedPointer<PointerData>>,
    pub cursor_surface: Option<wl_surface::WlSurface>,
    pub cursor_shown: Option<egui::CursorIcon>,
    /// Viewport the cursor was last asserted on. The compositor
    /// resets the cursor shape when the pointer enters a surface,
    /// so entering a new surface must re-assert even if the icon
    /// is unchanged (e.g. bar migrated to the second monitor).
    pub cursor_for_viewport: Option<egui::ViewportId>,
    pub shm: Shm,
    /// Scratch wl_surface backing the GL dummy window surface; kept
    /// alive for the process lifetime (never committed).
    pub _scratch_surface: wl_surface::WlSurface,
    /// Surface currently holding keyboard focus (SCTK key events
    /// carry no surface; focus arrives via enter/leave).
    pub keyboard_surface: Option<wl_surface::WlSurface>,
    pub egui_ctx: EguiContext,
    pub app: ShellApp,
    pub gl: Gl,
    pub surfaces: Vec<SurfaceRec>,
    pub outputs: Vec<OutputSnap>,
    pub modifiers: egui::Modifiers,
    pub control_rx: Receiver<ControlCommand>,
    pub shell_event_rx: Receiver<ShellEvent>,
    pub started: Instant,
    pub launcher_cmd_at: Option<Instant>,
    pub verbose: bool,
    pub exit: bool,
}

pub fn run_shell(core: Arc<Core>, control_rx: Receiver<ControlCommand>, verbose: bool) -> i32 {
    install_signals();
    let conn = match Connection::connect_to_env() {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("zerodyne: cannot connect to Wayland: {error}");
            return 1;
        }
    };
    let (globals, mut event_queue) = match wayland_client::globals::registry_queue_init(&conn) {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("zerodyne: wayland registry: {error}");
            return 1;
        }
    };
    let qh = event_queue.handle();
    let compositor = match CompositorState::bind(&globals, &qh) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("zerodyne: wl_compositor unavailable: {error}");
            return 1;
        }
    };
    let layer_shell = match LayerShell::bind(&globals, &qh) {
        Ok(shell) => Some(shell),
        Err(error) => {
            eprintln!("zerodyne: wlr-layer-shell unavailable: {error}");
            return 1;
        }
    };
    let session_lock_state = SessionLockState::new(&globals, &qh);
    let shm = match Shm::bind(&globals, &qh) {
        Ok(shm) => shm,
        Err(error) => {
            eprintln!("zerodyne: wl_shm unavailable: {error}");
            return 1;
        }
    };

    let egui_ctx = EguiContext::default();
    fonts::install(&egui_ctx);
    let tokens = Tokens::shell(true);
    tokens.apply(&egui_ctx);
    let (shell_events_tx, shell_events_rx) = std::sync::mpsc::channel();
    let app = ShellApp::new(core, tokens, shell_events_tx);

    let wl_display = conn.backend().display_ptr() as *mut c_void;
    let scratch_surface = compositor.create_surface(&qh);
    let gl = match Gl::new(wl_display, scratch_surface.id().as_ptr() as *mut c_void) {
        Ok(gl) => gl,
        Err(error) => {
            eprintln!("zerodyne: {error}");
            return 1;
        }
    };

    let mut backend = Backend {
        conn,
        compositor,
        layer_shell,
        session_lock_state,
        session_lock: None,
        lock_reply: None,
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        keyboard: None,
        pointer: None,
        themed_pointer: None,
        cursor_surface: None,
        cursor_shown: None,
        cursor_for_viewport: None,
        shm,
        keyboard_surface: None,
        _scratch_surface: scratch_surface,
        egui_ctx,
        app,
        gl,
        surfaces: Vec::new(),
        outputs: Vec::new(),
        modifiers: egui::Modifiers::default(),
        control_rx,
        shell_event_rx: shell_events_rx,
        started: Instant::now(),
        launcher_cmd_at: None,
        verbose,
        exit: false,
    };
    backend.refresh_outputs(None);
    backend.main_loop(&mut event_queue, &qh)
}

mod event_loop;

mod surfaces;

mod render;

impl Backend {
    pub fn surface_index(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces
            .iter()
            .position(|rec| rec.role.wl_surface() == surface)
    }

    pub fn resize_egl(&mut self, index: usize, logical: (u32, u32)) {
        let scale = self.surfaces[index].scale.max(1) as u32;
        if self.surfaces[index].egl.is_none() {
            let ptr = self.surfaces[index].role.wl_surface().id().as_ptr() as *mut c_void;
            match self.gl.create_window(
                ptr,
                (logical.0 * scale).max(1) as i32,
                (logical.1 * scale).max(1) as i32,
            ) {
                Ok(window) => self.surfaces[index].egl = Some(window),
                Err(error) => eprintln!("zerodyne: EGL window create failed: {error}"),
            }
        } else {
            let window = self.surfaces[index].egl.as_ref().unwrap();
            self.gl.resize_window(
                window,
                (logical.0 * scale).max(1) as i32,
                (logical.1 * scale).max(1) as i32,
            );
        }
        self.surfaces[index].size = logical;
        self.surfaces[index].configured = true;
        self.surfaces[index].dirty = true;
    }
}

/// `now + delay` capped: egui reports `Duration::MAX` for "never
/// repaint", which overflows `Instant` arithmetic.
fn add_capped(now: Instant, delay: Duration) -> Instant {
    now.checked_add(delay)
        .unwrap_or_else(|| now + Duration::from_secs(3600))
}

mod layer;
use layer::*;
fn clear_color(kind: SurfaceKind, palette: zerodyne_ui::theme::Palette) -> [f32; 4] {
    let c = match kind {
        SurfaceKind::Wallpaper | SurfaceKind::LockMain | SurfaceKind::LockDark => {
            palette.background
        }
        _ => egui::Color32::TRANSPARENT,
    };
    [
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
        c.a() as f32 / 255.0,
    ]
}

/// egui cursor -> Wayland cursor shape/theme icon.
fn map_cursor(icon: egui::CursorIcon) -> SctkCursorIcon {
    use egui::CursorIcon as E;
    match icon {
        E::Default => SctkCursorIcon::Default,
        E::PointingHand => SctkCursorIcon::Pointer,
        E::Text => SctkCursorIcon::Text,
        E::Grab => SctkCursorIcon::Grab,
        E::Grabbing => SctkCursorIcon::Grabbing,
        E::Crosshair => SctkCursorIcon::Crosshair,
        E::Help => SctkCursorIcon::Help,
        E::Move => SctkCursorIcon::Move,
        E::Progress => SctkCursorIcon::Progress,
        E::Wait => SctkCursorIcon::Wait,
        E::ResizeHorizontal => SctkCursorIcon::EwResize,
        E::ResizeVertical => SctkCursorIcon::NsResize,
        E::ResizeNorth => SctkCursorIcon::NResize,
        E::ResizeSouth => SctkCursorIcon::SResize,
        E::ResizeEast => SctkCursorIcon::EResize,
        E::ResizeWest => SctkCursorIcon::WResize,
        E::ResizeNwSe => SctkCursorIcon::NwseResize,
        E::ResizeNeSw => SctkCursorIcon::NeswResize,
        _ => SctkCursorIcon::Default,
    }
}

/// Wall-clock milliseconds for cross-thread timing logs.
fn timing_now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
