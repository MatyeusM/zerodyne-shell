use super::*;

impl Backend {
    pub(super) fn render_dirty(&mut self, qh: &QueueHandle<Self>) -> u64 {
        let mut rendered = 0u64;
        let now = Instant::now();
        let generation = self.app.generation;
        let animating = self.app.has_active_animation();
        for index in 0..self.surfaces.len() {
            if self.app.lock_state() != LockState::Unlocked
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
}
