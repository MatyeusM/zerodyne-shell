//! Minimal EGL + `wl_egl_window` + glow glue for layer surfaces.
//!
//! Direct FFI (linked against system `libEGL` / `libwayland-egl`)
//! instead of a binding crate: the surface area is ~10 entry points,
//! and this avoids depending on one crate's version-specific API.
//! One shared EGL context serves every layer surface; egui renders
//! into whichever surface is current via `egui_glow::Painter`.

#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::Arc;

use glow::HasContext as _;

type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;

const EGL_NONE: c_int = 0x3038;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_WINDOW_BIT: c_int = 0x0004;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_BIT: c_int = 0x0008;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_DEPTH_SIZE: c_int = 0x3025;
const EGL_STENCIL_SIZE: c_int = 0x3026;
const EGL_OPENGL_API: c_int = 0x30A2;
const EGL_CONTEXT_MAJOR_VERSION: c_int = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: c_int = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: c_int = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_MASK: c_int = 0x00000004;
const EGL_PLATFORM_WAYLAND_EXT: u32 = 0x31D8;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> *mut c_void;
    fn eglInitialize(display: EglDisplay, major: *mut c_int, minor: *mut c_int) -> u8;
    fn eglTerminate(display: EglDisplay) -> u8;
    fn eglBindAPI(api: c_int) -> u8;
    fn eglChooseConfig(
        display: EglDisplay,
        attrib_list: *const c_int,
        configs: *mut EglConfig,
        config_size: c_int,
        num_config: *mut c_int,
    ) -> u8;
    fn eglCreateContext(
        display: EglDisplay,
        config: EglConfig,
        share_context: EglContext,
        attrib_list: *const c_int,
    ) -> EglContext;
    fn eglDestroyContext(display: EglDisplay, context: EglContext) -> u8;
    fn eglCreateWindowSurface(
        display: EglDisplay,
        config: EglConfig,
        native_window: *mut c_void,
        attrib_list: *const c_int,
    ) -> EglSurface;
    fn eglDestroySurface(display: EglDisplay, surface: EglSurface) -> u8;
    fn eglMakeCurrent(
        display: EglDisplay,
        draw: EglSurface,
        read: EglSurface,
        context: EglContext,
    ) -> u8;
    fn eglSwapBuffers(display: EglDisplay, surface: EglSurface) -> u8;
    fn eglGetError() -> c_int;
}

#[link(name = "wayland-egl")]
unsafe extern "C" {
    fn wl_egl_window_create(surface: *mut c_void, width: c_int, height: c_int) -> *mut c_void;
    fn wl_egl_window_resize(window: *mut c_void, width: c_int, height: c_int, dx: c_int, dy: c_int);
    fn wl_egl_window_destroy(window: *mut c_void);
}

type GetPlatformDisplayExtFn = unsafe extern "C" fn(u32, *mut c_void, *const c_int) -> EglDisplay;

fn last_error(what: &str) -> String {
    format!("egl: {what} failed (error 0x{:x})", unsafe {
        eglGetError()
    })
}

/// An EGL window surface bound to one `wl_surface` via `wl_egl_window`.
pub struct EglWindow {
    surface: EglSurface,
    wl_window: *mut c_void,
}

/// Shared GL context + egui painter. Lives on the backend thread only.
pub struct Gl {
    display: EglDisplay,
    context: EglContext,
    config: EglConfig,
    /// Scratch window surface kept current while the painter/context
    /// exist, so GL queries (GL_VERSION at painter creation) always
    /// succeed. Mesa's Wayland EGL has no pbuffer surfaces.
    dummy: Option<EglWindow>,
    painter: egui_glow::Painter,
}

impl Gl {
    /// Initialise EGL on the Wayland platform display behind `conn`.
    pub fn new(wl_display: *mut c_void, dummy_surface_ptr: *mut c_void) -> Result<Self, String> {
        if wl_display.is_null() {
            return Err("egl: null wl_display (wayland sys backend required)".to_string());
        }
        let get_platform_display: GetPlatformDisplayExtFn = unsafe {
            let name = CString::new("eglGetPlatformDisplayEXT").unwrap();
            let addr = eglGetProcAddress(name.as_ptr());
            if addr.is_null() {
                return Err("egl: eglGetPlatformDisplayEXT not available".to_string());
            }
            std::mem::transmute(addr)
        };
        let display = unsafe {
            get_platform_display(EGL_PLATFORM_WAYLAND_EXT, wl_display, ptr_or_null_attribs())
        };
        if display.is_null() {
            return Err(last_error("eglGetPlatformDisplayEXT"));
        }
        let mut major: c_int = 0;
        let mut minor: c_int = 0;
        if unsafe { eglInitialize(display, &mut major, &mut minor) } == 0 {
            return Err(last_error("eglInitialize"));
        }
        if unsafe { eglBindAPI(EGL_OPENGL_API) } == 0 {
            return Err(last_error("eglBindAPI"));
        }
        let attribs: [c_int; 18] = [
            EGL_SURFACE_TYPE,
            EGL_WINDOW_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_BIT,
            EGL_RED_SIZE,
            8,
            EGL_GREEN_SIZE,
            8,
            EGL_BLUE_SIZE,
            8,
            EGL_ALPHA_SIZE,
            8,
            EGL_DEPTH_SIZE,
            0,
            EGL_STENCIL_SIZE,
            0,
            EGL_NONE,
            0,
        ];
        let mut config: EglConfig = std::ptr::null_mut();
        let mut num_config: c_int = 0;
        if unsafe { eglChooseConfig(display, attribs.as_ptr(), &mut config, 1, &mut num_config) }
            == 0
            || num_config < 1
        {
            return Err(last_error("eglChooseConfig"));
        }
        let context_attribs: [c_int; 7] = [
            EGL_CONTEXT_MAJOR_VERSION,
            3,
            EGL_CONTEXT_MINOR_VERSION,
            0,
            EGL_CONTEXT_OPENGL_PROFILE_MASK,
            EGL_CONTEXT_OPENGL_CORE_PROFILE_MASK,
            EGL_NONE,
        ];
        let context = unsafe {
            eglCreateContext(
                display,
                config,
                std::ptr::null_mut(),
                context_attribs.as_ptr(),
            )
        };
        if context.is_null() {
            return Err(last_error("eglCreateContext"));
        }
        // Make a scratch window surface current before creating the
        // painter (it queries GL_VERSION): Mesa Wayland EGL cannot
        // do pbuffers, so a real 1x1 window surface stands in.
        let dummy_surface = dummy_surface_ptr;
        let dummy_wl_window = unsafe { wl_egl_window_create(dummy_surface, 1, 1) };
        if dummy_wl_window.is_null() {
            return Err("egl: wl_egl_window_create (scratch) returned null".to_string());
        }
        let surface_attribs: [c_int; 1] = [EGL_NONE];
        let dummy_egl = unsafe {
            eglCreateWindowSurface(display, config, dummy_wl_window, surface_attribs.as_ptr())
        };
        if dummy_egl.is_null() {
            return Err(last_error("eglCreateWindowSurface (scratch)"));
        }
        if unsafe { eglMakeCurrent(display, dummy_egl, dummy_egl, context) } == 0 {
            return Err(last_error("eglMakeCurrent (scratch)"));
        }
        // glow loads GL entry points through EGL's proc-address table.
        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function(|name| {
                let c_name = CString::new(name).unwrap_or_else(|_| CString::new("").unwrap());
                eglGetProcAddress(c_name.as_ptr()) as *const c_void
            })
        });
        let painter = egui_glow::Painter::new(gl, "", None, true)
            .map_err(|e| format!("egui_glow painter: {e}"))?;
        Ok(Self {
            display,
            context,
            config,
            dummy: Some(EglWindow {
                surface: dummy_egl,
                wl_window: dummy_wl_window,
            }),
            painter,
        })
    }

    /// Create an EGL window surface for `wl_surface` at device-pixel size.
    pub fn create_window(
        &self,
        wl_surface: *mut c_void,
        width: c_int,
        height: c_int,
    ) -> Result<EglWindow, String> {
        let wl_window = unsafe { wl_egl_window_create(wl_surface, width.max(1), height.max(1)) };
        if wl_window.is_null() {
            return Err("egl: wl_egl_window_create returned null".to_string());
        }
        let attribs: [c_int; 1] = [EGL_NONE];
        let surface = unsafe {
            eglCreateWindowSurface(self.display, self.config, wl_window, attribs.as_ptr())
        };
        if surface.is_null() {
            unsafe { wl_egl_window_destroy(wl_window) };
            return Err(last_error("eglCreateWindowSurface"));
        }
        Ok(EglWindow { surface, wl_window })
    }

    pub fn resize_window(&self, window: &EglWindow, width: c_int, height: c_int) {
        unsafe {
            wl_egl_window_resize(window.wl_window, width.max(1), height.max(1), 0, 0);
        }
    }

    pub fn destroy_window(&self, window: EglWindow) {
        unsafe {
            eglDestroySurface(self.display, window.surface);
            wl_egl_window_destroy(window.wl_window);
        }
    }

    /// Render one egui pass into `window` and swap. `clear` is the
    /// surface background (fully transparent surfaces paint their own;
    /// the painter contract expects a cleared buffer).
    pub fn render(
        &mut self,
        window: &EglWindow,
        size_px: [u32; 2],
        pixels_per_point: f32,
        clear: [f32; 4],
        clipped: &[egui::ClippedPrimitive],
        textures_delta: &mut egui::TexturesDelta,
    ) -> Result<(), String> {
        if unsafe { eglMakeCurrent(self.display, window.surface, window.surface, self.context) }
            == 0
        {
            return Err(last_error("eglMakeCurrent"));
        }
        unsafe {
            let gl = self.painter.gl();
            gl.clear_color(clear[0], clear[1], clear[2], clear[3]);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self.painter
            .paint_and_update_textures(size_px, pixels_per_point, clipped, textures_delta);
        if unsafe { eglSwapBuffers(self.display, window.surface) } == 0 {
            return Err(last_error("eglSwapBuffers"));
        }
        Ok(())
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        if let Some(dummy) = self.dummy.take() {
            unsafe {
                eglMakeCurrent(self.display, dummy.surface, dummy.surface, self.context);
            }
            self.painter.destroy();
            unsafe {
                eglDestroySurface(self.display, dummy.surface);
                wl_egl_window_destroy(dummy.wl_window);
                eglDestroyContext(self.display, self.context);
                eglTerminate(self.display);
            }
        }
    }
}

fn ptr_or_null_attribs() -> *const c_int {
    // eglGetPlatformDisplayEXT takes an optional attrib list; NULL is
    // valid and means platform defaults.
    std::ptr::null()
}
