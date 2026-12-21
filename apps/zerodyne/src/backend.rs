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
use zerodyne_ui::shell::{DesiredSurface, OutputSnap, ShellApp, ShellEvent, SurfaceKind};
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
    backend.refresh_outputs();
    backend.main_loop(&mut event_queue, &qh)
}

impl Backend {
    fn main_loop(
        &mut self,
        event_queue: &mut wayland_client::EventQueue<Self>,
        qh: &QueueHandle<Self>,
    ) -> i32 {
        let mut stats_at = Instant::now();
        let mut iterations: u64 = 0;
        let mut renders: u64 = 0;
        loop {
            iterations += 1;
            if self.verbose && stats_at.elapsed() >= Duration::from_secs(1) {
                eprintln!(
                    "zerodyne: stats iterations={iterations} renders={renders} gen={} surfaces={}",
                    self.app.generation,
                    self.surfaces.len()
                );
                stats_at = Instant::now();
                iterations = 0;
                renders = 0;
            }
            if EXIT_REQUESTED.load(Ordering::Relaxed) || self.exit {
                break;
            }
            self.drain_control();
            self.drain_shell_events(qh);
            if self.exit {
                break;
            }
            let timeout_ms = self.compute_timeout_ms();
            match event_queue.prepare_read() {
                Some(guard) => {
                    let fd = guard.connection_fd().as_raw_fd();
                    let mut pfd = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                    if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                        let _ = guard.read();
                    }
                    // Dropping an unread guard cancels the read window.
                }
                None => {
                    std::thread::sleep(Duration::from_millis(timeout_ms.max(1) as u64));
                }
            }
            let _ = event_queue.dispatch_pending(self);
            let _ = self.conn.flush();
            self.app.logic(&self.egui_ctx);
            // Drain again after logic(): PAM success queues
            // UnlockRequested inside logic(), and unlock_and_destroy
            // must reach the compositor BEFORE reconcile() destroys
            // the lock surfaces — otherwise Hyprland sees surfaces
            // destroyed while locked and fail-safes into its
            // crashed-lockscreen screen.
            self.drain_shell_events(qh);
            self.reconcile(qh);
            renders += self.render_dirty(qh);
        }
        // Destroy EGL windows while the GL context is still alive.
        let surfaces = std::mem::take(&mut self.surfaces);
        for rec in surfaces {
            if let Some(window) = rec.egl {
                self.gl.destroy_window(window);
            }
        }
        0
    }

    fn compute_timeout_ms(&self) -> i32 {
        let generation = self.app.generation;
        if self
            .surfaces
            .iter()
            .any(|s| s.dirty || !s.pending.is_empty() || generation != s.gen_seen)
        {
            return 0;
        }
        let now = Instant::now();
        let mut due = self.app.next_poll_due();
        // Per-surface repaint deadlines only matter while animating;
        // otherwise a stale (past) deadline would pin the timeout at
        // zero and busy-spin the loop.
        if self.app.has_active_animation() {
            for rec in &self.surfaces {
                if rec.repaint_at < due {
                    due = rec.repaint_at;
                }
            }
        }
        let wait = due.saturating_duration_since(now);
        // Floor at 5ms: a due time in the past is processed next
        // iteration; never busy-spin on scheduler state alone.
        wait.as_millis().clamp(5, 16) as i32
    }

    fn drain_shell_events(&mut self, qh: &QueueHandle<Self>) {
        while let Ok(event) = self.shell_event_rx.try_recv() {
            match event {
                ShellEvent::LockRequested => self.begin_lock(qh),
                ShellEvent::UnlockRequested => {
                    if let Some(lock) = self.session_lock.take() {
                        lock.unlock();
                    }
                }
            }
        }
    }

    fn begin_lock(&mut self, qh: &QueueHandle<Self>) {
        if self.session_lock.is_some() {
            return;
        }
        match self.session_lock_state.lock(qh) {
            Ok(lock) => self.session_lock = Some(lock),
            Err(error) => {
                eprintln!(
                    "zerodyne: session lock failed (ext-session-lock unavailable?): {error:?}"
                );
            }
        }
    }

    fn drain_control(&mut self) {
        while let Ok(command) = self.control_rx.try_recv() {
            match command {
                ControlCommand::Quit => self.exit = true,
                ControlCommand::ToggleLauncher => {
                    let at = Instant::now();
                    self.app.toggle_launcher();
                    if self.verbose {
                        eprintln!(
                            "zerodyne: timing backend drain t={} opening={}",
                            timing_now_ms(),
                            self.app.launcher_open
                        );
                    }
                    self.launcher_cmd_at = if self.app.launcher_open {
                        Some(at)
                    } else {
                        None
                    };
                }
                ControlCommand::TogglePower => self.app.toggle_power(),
                ControlCommand::Lock(reply) => {
                    let _ = reply.send(self.app.lock());
                }
                ControlCommand::Unlock => self.app.unlock(),
                ControlCommand::LockStatus(reply) => {
                    let _ = reply.send(self.app.lock_status());
                }
                ControlCommand::WallpaperUpdate => self.app.request_wallpaper_rebake(),
            }
        }
    }

    pub fn refresh_outputs(&mut self) {
        self.outputs = self
            .output_state
            .outputs()
            .filter_map(|output| {
                let info = self.output_state.info(&output)?;
                let name = info
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("output-{}", info.id));
                let logical =
                    info.logical_size
                        .map(|(w, h)| (w.max(0) as u32, h.max(0) as u32))
                        .or_else(|| {
                            info.modes.iter().find(|m| m.current).map(|m| {
                                (m.dimensions.0.max(0) as u32, m.dimensions.1.max(0) as u32)
                            })
                        })
                        .unwrap_or((0, 0));
                Some(OutputSnap {
                    name,
                    logical_size: logical,
                    scale: info.scale_factor.max(1),
                })
            })
            .collect();
    }

    fn wl_output_for(&self, name: &str) -> Option<wl_output::WlOutput> {
        let index = self.outputs.iter().position(|o| o.name == name)?;
        self.output_state.outputs().nth(index)
    }

    fn reconcile(&mut self, qh: &QueueHandle<Self>) {
        let outputs = self.outputs.clone();
        let desired = self.app.desired_surfaces(&outputs);
        let mut index = 0;
        while index < self.surfaces.len() {
            let rec = &self.surfaces[index];
            let keep = !rec.closed
                && desired
                    .iter()
                    .any(|d| d.kind == rec.kind && d.output == rec.output);
            if keep {
                index += 1;
                continue;
            }
            let rec = self.surfaces.remove(index);
            if self.verbose {
                eprintln!("zerodyne: destroy {:?} on {}", rec.kind, rec.output);
            }
            if let Some(window) = rec.egl {
                self.gl.destroy_window(window);
            }
        }
        for want in &desired {
            let exists = self
                .surfaces
                .iter()
                .any(|s| s.kind == want.kind && s.output == want.output);
            if !exists {
                self.create_surface(qh, want, &outputs);
            }
        }
    }

    fn create_surface(
        &mut self,
        qh: &QueueHandle<Self>,
        want: &DesiredSurface,
        outputs: &[OutputSnap],
    ) {
        let output_snap = outputs.iter().find(|o| o.name == want.output);
        let scale = output_snap.map(|o| o.scale).unwrap_or(1).max(1);
        let is_lock = matches!(want.kind, SurfaceKind::LockMain | SurfaceKind::LockDark);
        if is_lock && self.session_lock.is_none() {
            return; // lock surfaces are created once the lock engages
        }
        let wl_output = self.wl_output_for(&want.output);
        let wl_surface = self.compositor.create_surface(qh);
        let viewport_id =
            ViewportId::from_hash_of(("zerodyne-surface", want.kind, want.output.as_str()));
        let role = if is_lock {
            let session_lock = self.session_lock.as_ref().expect("checked above");
            SurfaceRole::Lock(session_lock.create_lock_surface(
                wl_surface.clone(),
                wl_output.as_ref().expect("lock needs an output"),
                qh,
            ))
        } else {
            let Some(layer_shell) = self.layer_shell.as_ref() else {
                eprintln!("zerodyne: layer shell vanished");
                return;
            };
            let layer = layer_shell.create_layer_surface(
                qh,
                wl_surface.clone(),
                layer_for(want.kind),
                Some(namespace_for(want.kind)),
                wl_output.as_ref(),
            );
            configure_layer(want.kind, &layer);
            SurfaceRole::Layer(layer)
        };
        // Initial EGL size is a guess; the configure event resizes.
        // Session-lock surfaces defer EGL creation to configure:
        // their first commit must already carry a buffer (a null
        // first commit is a protocol error for ext-session-lock).
        let (guess_w, guess_h) = initial_size(want.kind, output_snap);
        let device_w = (guess_w * scale as u32).max(1);
        let device_h = (guess_h * scale as u32).max(1);
        let egl = if is_lock {
            None
        } else {
            match self.gl.create_window(
                wl_surface.id().as_ptr() as *mut c_void,
                device_w as i32,
                device_h as i32,
            ) {
                Ok(window) => Some(window),
                Err(error) => {
                    eprintln!(
                        "zerodyne: EGL window for {:?} on {}: {error}",
                        want.kind, want.output
                    );
                    None
                }
            }
        };
        if want.kind == SurfaceKind::Wallpaper {
            set_empty_input_region(self, qh, &wl_surface);
        }
        if want.kind == SurfaceKind::Panels {
            // Bar strip excluded (see panels_input_rects).
            let rects = panels_input_rects((guess_w, guess_h));
            set_input_region_rects(self, qh, &wl_surface, &rects);
        }
        if !is_lock {
            role.wl_surface().commit();
        }
        if self.verbose {
            eprintln!(
                "zerodyne: create {:?} on {} ({}x{} logical, scale {})",
                want.kind, want.output, guess_w, guess_h, scale
            );
        }
        self.surfaces.push(SurfaceRec {
            kind: want.kind,
            output: want.output.clone(),
            role,
            viewport_id,
            egl,
            size: (guess_w, guess_h),
            scale,
            pending: Vec::new(),
            dirty: true,
            configured: false,
            closed: false,
            keyboard_focus: false,
            pointer_inside: false,
            repaint_at: Instant::now(),
            gen_seen: 0,
        });
    }

    fn render_dirty(&mut self, qh: &QueueHandle<Self>) -> u64 {
        let mut rendered = 0u64;
        let now = Instant::now();
        let generation = self.app.generation;
        let animating = self.app.has_active_animation();
        for index in 0..self.surfaces.len() {
            if self.app.locked
                && !matches!(
                    self.surfaces[index].kind,
                    SurfaceKind::LockMain | SurfaceKind::LockDark
                )
            {
                // Compositor blanks non-lock surfaces while locked;
                // don't burn frames rendering them.
                self.surfaces[index].gen_seen = generation;
                continue;
            }
            let needs = {
                let rec = &self.surfaces[index];
                rec.configured
                    && rec.egl.is_some()
                    && (!rec.pending.is_empty()
                        || rec.dirty
                        || generation != rec.gen_seen
                        || (animating && now >= rec.repaint_at))
            };
            if needs {
                rendered += 1;
                self.render_one(index, qh);
            }
        }
        rendered
    }

    fn render_one(&mut self, index: usize, qh: &QueueHandle<Self>) {
        let (kind, output_name, size, scale, viewport_id) = {
            let rec = &self.surfaces[index];
            (
                rec.kind,
                rec.output.clone(),
                rec.size,
                rec.scale,
                rec.viewport_id,
            )
        };
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let events = std::mem::take(&mut self.surfaces[index].pending);
        self.surfaces[index].dirty = false;
        let size_px = [
            size.0.saturating_mul(scale.max(1) as u32),
            size.1.saturating_mul(scale.max(1) as u32),
        ];
        let pixels_per_point = scale.max(1) as f32;
        let input = RawInput {
            viewport_id,
            viewports: std::iter::once((viewport_id, ViewportInfo::default())).collect(),
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(size.0 as f32, size.1 as f32),
            )),
            max_texture_side: Some(8192),
            time: Some(self.started.elapsed().as_secs_f64()),
            predicted_dt: 1.0 / 60.0,
            events,
            focused: true,
            ..RawInput::default()
        };

        let paint_started = Instant::now();
        let mut full_output = self
            .egui_ctx
            .run_ui(input, |ui| self.app.paint_surface(kind, ui, &output_name));
        let paint_elapsed = paint_started.elapsed();
        if matches!(kind, SurfaceKind::Launcher | SurfaceKind::Panels)
            && paint_elapsed > Duration::from_millis(8)
        {
            eprintln!(
                "zerodyne: timing slow paint {kind:?} {paint_elapsed:?} t={}",
                timing_now_ms()
            );
        }
        let cursor_icon = full_output.platform_output.cursor_icon;
        if self.surfaces[index].pointer_inside
            && (self.cursor_for_viewport != Some(viewport_id)
                || self.cursor_shown != Some(cursor_icon))
        {
            self.cursor_shown = Some(cursor_icon);
            self.cursor_for_viewport = Some(viewport_id);
            if self.verbose {
                eprintln!(
                    "zerodyne: timing cursor {cursor_icon:?} on {:?}",
                    self.surfaces[index].kind
                );
            }
            if self.verbose
                && let Some(themed) = &self.themed_pointer
                && let Err(error) = themed.set_cursor(&self.conn, map_cursor(cursor_icon))
            {
                eprintln!("zerodyne: set_cursor failed: {error:?}");
            }
        }
        let clipped = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let raw_delay = full_output
            .viewport_output
            .get(&viewport_id)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::from_millis(100));
        // egui reports zero/MAX delays for custom viewports; floor
        // the pacing so an idle shell does not render in a loop.
        let floor = if self.app.has_active_animation() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(100)
        };
        let repaint_delay = if raw_delay > Duration::from_secs(3600) {
            Duration::from_secs(3600)
        } else {
            raw_delay.max(floor)
        };
        self.surfaces[index].gen_seen = self.app.generation;
        if repaint_delay < Duration::from_millis(34) {
            let surface = self.surfaces[index].role.wl_surface().clone();
            surface.frame(qh, surface.clone());
        }
        let clear = clear_color(kind, self.app.tokens.palette);
        let result = {
            let window = self.surfaces[index]
                .egl
                .as_ref()
                .expect("checked by caller");
            self.gl.render(
                window,
                size_px,
                pixels_per_point,
                clear,
                &clipped,
                &mut full_output.textures_delta,
            )
        };
        if kind == SurfaceKind::Launcher
            && let Some(at) = self.launcher_cmd_at.take()
        {
            eprintln!(
                "zerodyne: timing launcher first frame +{:?} after drain t={}",
                at.elapsed(),
                timing_now_ms()
            );
        }
        if kind == SurfaceKind::Panels
            && self.app.tray_menu_open
            && self.app.tray_menu.is_some()
            && let Some(at) = self.app.tray_menu_opened_at.take()
        {
            eprintln!(
                "zerodyne: timing tray menu first frame +{:?} after click t={}",
                at.elapsed(),
                timing_now_ms()
            );
        }
        if kind == SurfaceKind::Toasts {
            // Pointer input only over the painted toast cards
            // (QML `mask: Region(item=toastColumn)`).
            let rects: Vec<(i32, i32, i32, i32)> = self
                .app
                .toasts_rects
                .iter()
                .map(|r| {
                    (
                        r.min.x as i32,
                        r.min.y as i32,
                        r.width().max(0.0) as i32,
                        r.height().max(0.0) as i32,
                    )
                })
                .collect();
            let surface = self.surfaces[index].role.wl_surface().clone();
            set_input_region_rects(self, qh, &surface, &rects);
        }
        if kind == SurfaceKind::Panels {
            let rects = panels_input_rects(size);
            let surface = self.surfaces[index].role.wl_surface().clone();
            set_input_region_rects(self, qh, &surface, &rects);
        }
        self.surfaces[index].repaint_at = add_capped(Instant::now(), repaint_delay);
        if let Err(error) = result {
            eprintln!("zerodyne: render {kind:?} on {output_name}: {error}");
            self.surfaces[index].repaint_at = Instant::now() + Duration::from_secs(1);
        }
    }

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

fn layer_for(kind: SurfaceKind) -> Layer {
    match kind {
        SurfaceKind::Wallpaper => Layer::Background,
        SurfaceKind::Bar => Layer::Top,
        SurfaceKind::Panels | SurfaceKind::Launcher | SurfaceKind::Toasts => Layer::Overlay,
        SurfaceKind::LockMain | SurfaceKind::LockDark => Layer::Overlay,
    }
}

fn namespace_for(kind: SurfaceKind) -> &'static str {
    match kind {
        SurfaceKind::Wallpaper => "zerodyne-wallpaper",
        SurfaceKind::Bar => "zerodyne-bar",
        SurfaceKind::Panels => "zerodyne-panels",
        SurfaceKind::Launcher => "zerodyne-launcher",
        SurfaceKind::Toasts => "zerodyne-toasts",
        SurfaceKind::LockMain | SurfaceKind::LockDark => "zerodyne-lock",
    }
}

fn configure_layer(kind: SurfaceKind, layer: &LayerSurface) {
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

fn initial_size(kind: SurfaceKind, output: Option<&OutputSnap>) -> (u32, u32) {
    let (ow, oh) = output.map(|o| o.logical_size).unwrap_or((0, 0));
    match kind {
        SurfaceKind::Bar => (ow, 32),
        _ => (ow.max(1), oh.max(1)),
    }
}

/// Panels input region: everything below the 32px bar strip.
/// The fullscreen Overlay surface otherwise swallows clicks bound
/// for the bar (its scrim just closes the open panel), making it
/// impossible to switch directly from one tray menu/panel to
/// another. Paint is unaffected (scrims still cover the bar).
fn panels_input_rects(size: (u32, u32)) -> Vec<(i32, i32, i32, i32)> {
    const BAR_H: i32 = 32;
    let (w, h) = (size.0 as i32, size.1 as i32);
    if w <= 0 || h <= BAR_H {
        Vec::new()
    } else {
        vec![(0, BAR_H, w, h - BAR_H)]
    }
}

/// Empty input region: the surface never receives pointer events
/// (wallpaper click-through; also the closed state for panel/toast
/// overlay surfaces later).
fn set_empty_input_region(
    backend: &Backend,
    qh: &QueueHandle<Backend>,
    surface: &wl_surface::WlSurface,
) {
    set_input_region_rects(backend, qh, surface, &[]);
}

fn set_input_region_rects(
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
