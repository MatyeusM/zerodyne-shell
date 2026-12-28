use super::*;

impl Backend {
    pub(super) fn main_loop(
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
}
