//! SCTK handler trait implementations for `Backend`: compositor
//! frame/scale events, outputs, seats (keyboard/pointer translation
//! to egui events), layer-shell configures, session lock.

use egui::{Event, MouseWheelUnit, TouchPhase, Vec2, pos2};
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    PointerEvent, PointerEventKind, PointerHandler, ThemeSpec,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockSurface, SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use wayland_client::{Connection, QueueHandle};

use super::Backend;
use super::input::{egui_key, modifiers_from_sctk, pointer_button};

impl CompositorHandler for Backend {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(index) = self.surface_index(surface) {
            let rec = &mut self.surfaces[index];
            rec.scale = new_factor.max(1);
            rec.dirty = true;
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        // Vsync wake-up: only re-render if the surface is due
        // (its egui repaint delay has elapsed), avoiding a busy loop
        // at compositor refresh rate while idle.
        if let Some(index) = self.surface_index(surface)
            && std::time::Instant::now() >= self.surfaces[index].repaint_at
        {
            self.surfaces[index].dirty = true;
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Backend {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.refresh_outputs(None);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.refresh_outputs(None);
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // SCTK removes this output only after returning from the callback.
        self.refresh_outputs(Some(&output));
    }
}

impl SeatHandler for Backend {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(error) => eprintln!("zerodyne: keyboard unavailable: {error}"),
            }
        }
        if capability == Capability::Pointer
            && self.pointer.is_none()
            && self.themed_pointer.is_none()
        {
            if self.cursor_surface.is_none() {
                self.cursor_surface = Some(self.compositor.create_surface(qh));
            }
            let cursor_surface = self.cursor_surface.clone().expect("just created");
            match self.seat_state.get_pointer_with_theme(
                qh,
                &seat,
                self.shm.wl_shm(),
                cursor_surface,
                ThemeSpec::default(),
            ) {
                Ok(themed) => self.themed_pointer = Some(themed),
                Err(error) => {
                    eprintln!("zerodyne: themed pointer unavailable ({error:?}), plain fallback");
                    match self.seat_state.get_pointer(qh, &seat) {
                        Ok(pointer) => self.pointer = Some(pointer),
                        Err(error) => eprintln!("zerodyne: pointer unavailable: {error}"),
                    }
                }
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            self.keyboard.take();
        }
        if capability == Capability::Pointer {
            self.pointer.take();
            self.themed_pointer.take();
            self.cursor_shown = None;
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

mod input_events;

impl LayerShellHandler for Backend {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(index) = self.surface_index(layer.wl_surface()) {
            self.surfaces[index].closed = true;
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(index) = self.surface_index(layer.wl_surface()) else {
            return;
        };
        let new_size = (
            configure.new_size.0.max(self.surfaces[index].size.0.min(1)),
            configure.new_size.1,
        );
        // A zero component means "keep the requested size" for
        // anchored surfaces; fall back to the pre-configure guess.
        let size = (
            if configure.new_size.0 == 0 {
                self.surfaces[index].size.0
            } else {
                new_size.0
            },
            if configure.new_size.1 == 0 {
                self.surfaces[index].size.1
            } else {
                configure.new_size.1
            },
        );
        self.resize_egl(index, size);
        if self.verbose {
            eprintln!(
                "zerodyne: configure {:?} on {} -> {}x{}",
                self.surfaces[index].kind, self.surfaces[index].output, size.0, size.1
            );
        }
    }
}

impl SessionLockHandler for Backend {
    fn locked(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, session_lock: SessionLock) {
        self.session_lock = Some(session_lock);
        self.app.lock_confirmed();
        if let Some(reply) = self.lock_reply.take() {
            let _ = reply.send(Ok("ok".into()));
        }
        for rec in &mut self.surfaces {
            rec.dirty = true;
        }
    }

    fn finished(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, session_lock: SessionLock) {
        // A compositor may finish an already confirmed lock. SCTK
        // requires unlock_and_destroy in that case, destroy otherwise.
        if session_lock.is_locked() {
            session_lock.unlock();
        }
        self.session_lock = None;
        self.lock_failed("compositor ended session lock".into());
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(index) = self.surface_index(surface.wl_surface()) else {
            return;
        };
        self.resize_egl(index, configure.new_size);
    }
}

impl ProvidesRegistryState for Backend {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    smithay_client_toolkit::registry_handlers![OutputState, SeatState];
}

impl smithay_client_toolkit::shm::ShmHandler for Backend {
    fn shm_state(&mut self) -> &mut smithay_client_toolkit::shm::Shm {
        &mut self.shm
    }
}

smithay_client_toolkit::delegate_compositor!(Backend);
smithay_client_toolkit::delegate_shm!(Backend);
smithay_client_toolkit::delegate_output!(Backend);
smithay_client_toolkit::delegate_registry!(Backend);
smithay_client_toolkit::delegate_seat!(Backend);
smithay_client_toolkit::delegate_keyboard!(Backend);
smithay_client_toolkit::delegate_pointer!(Backend);
smithay_client_toolkit::delegate_layer!(Backend);
smithay_client_toolkit::delegate_session_lock!(Backend);
