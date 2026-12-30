use super::*;

impl Backend {
    pub fn refresh_outputs(&mut self, removed: Option<&wl_output::WlOutput>) {
        self.outputs = self
            .output_state
            .outputs()
            .filter(|output| Some(output) != removed)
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

    pub(super) fn wl_output_for(&self, name: &str) -> Option<wl_output::WlOutput> {
        // The snapshot omits outputs that have not received metadata.
        self.output_state.outputs().find(|output| {
            self.output_state.info(output).is_some_and(|info| {
                info.name.unwrap_or_else(|| format!("output-{}", info.id)) == name
            })
        })
    }

    pub(super) fn reconcile(&mut self, qh: &QueueHandle<Self>) {
        let outputs = self.outputs.clone();
        let desired = self.app.desired_surfaces(&outputs);
        let mut index = 0;
        while index < self.surfaces.len() {
            let rec = &mut self.surfaces[index];
            // Keep the same protocol surface when the main monitor changes.
            if matches!(rec.kind, SurfaceKind::LockMain | SurfaceKind::LockDark)
                && let Some(want) = desired.iter().find(|d| {
                    d.output == rec.output
                        && matches!(d.kind, SurfaceKind::LockMain | SurfaceKind::LockDark)
                })
                && rec.kind != want.kind
            {
                rec.kind = want.kind;
                rec.dirty = true;
            }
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
        let Some(wl_output) = wl_output.as_ref() else {
            return;
        };
        let wl_surface = self.compositor.create_surface(qh);
        if matches!(want.kind, SurfaceKind::Wallpaper | SurfaceKind::PerfTooltip) {
            // Set before the first commit. Never map a passive surface with
            // Wayland's default (whole-surface) input region on failure.
            let Ok(empty) = smithay_client_toolkit::compositor::Region::new(&self.compositor)
            else {
                return;
            };
            wl_surface.set_input_region(Some(empty.wl_region()));
        }
        let viewport_id =
            ViewportId::from_hash_of(("zerodyne-surface", want.kind, want.output.as_str()));
        let role = if is_lock {
            let session_lock = self.session_lock.as_ref().expect("checked above");
            SurfaceRole::Lock(session_lock.create_lock_surface(wl_surface.clone(), wl_output, qh))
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
                Some(wl_output),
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
}
