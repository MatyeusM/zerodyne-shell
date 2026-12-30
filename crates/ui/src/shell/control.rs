use super::*;

impl ShellApp {
    // -- IPC control surface (called by the host backend)-----------

    pub fn toggle_launcher(&mut self) {
        if self.launcher_open {
            self.launcher_open = false;
            self.launcher_opened_at = None;
            return;
        }
        self.launcher_open = true;
        self.launcher_opened_at = Some(Instant::now());
        eprintln!(
            "zerodyne: timing launcher toggle-open t={}",
            timing_now_ms()
        );
        self.launcher_query.clear();
        self.launcher_selected = 0;
        self.launcher_focus_pending = true;
        self.hover_armed = false;
        self.hover_anchor = None;
        self.spawn_launcher_reload();
    }

    pub(super) fn spawn_launcher_reload(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.launcher_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(zerodyne_core::desktop::applications());
        });
    }

    /// Drain launcher entry reloads + debounced frequency saves.
    pub(crate) fn logic_launcher(&mut self) {
        if let Some(rx) = self.launcher_rx.take() {
            if let Ok(entries) = rx.try_recv() {
                let freq = match &self.launcher_index {
                    Some(index) => index.freq().clone(),
                    None => zerodyne_core::desktop::load_freq(),
                };
                if let Some(opened_at) = self.launcher_opened_at.take() {
                    eprintln!(
                        "zerodyne: timing launcher scan ready +{:?} ({} entries) t={}",
                        opened_at.elapsed(),
                        entries.len(),
                        timing_now_ms()
                    );
                }
                self.launcher_index =
                    Some(zerodyne_core::desktop::LauncherIndex::new(entries, freq));
                self.generation += 1;
            } else {
                self.launcher_rx = Some(rx);
            }
        }
        if let Some(due) = self.launcher_save_due
            && Instant::now() >= due
        {
            self.launcher_save_due = None;
            if let Some(index) = &self.launcher_index {
                let freq = index.freq().clone();
                std::thread::spawn(move || {
                    let _ = zerodyne_core::desktop::save_freq(&freq);
                });
            }
        }
    }

    pub fn toggle_power(&mut self) {
        self.open_power = !self.open_power;
    }

    pub fn lock_state(&self) -> LockState {
        self.lock_state
    }

    /// Request surfaces immediately. Only Wayland can confirm the lock.
    pub fn lock(&mut self) -> Result<(), String> {
        if self.lock_state != LockState::Unlocked {
            return Err("lock already active".into());
        }
        self.shell_events
            .send(ShellEvent::LockRequested)
            .map_err(|_| "lock backend unavailable".to_string())?;
        self.reset_lock_auth();
        self.lock_epoch = self.lock_epoch.wrapping_add(1);
        self.lock_state = LockState::Locking;
        self.generation += 1;
        Ok(())
    }

    pub fn lock_confirmed(&mut self) {
        if self.lock_state == LockState::Locking {
            self.lock_state = LockState::Locked;
            self.generation += 1;
        }
    }

    pub fn lock_ended(&mut self) {
        self.lock_state = LockState::Unlocked;
        self.reset_lock_auth();
        self.generation += 1;
    }

    pub(super) fn apply_pam(&mut self, epoch: u64, result: Result<(), String>) {
        if epoch != self.lock_epoch
            || self.lock_state != LockState::Locked
            || !self.lock_authenticating
        {
            return;
        }
        if let Err(error) = result {
            eprintln!("zerodyne: lock pam: {error}");
            self.lock_authenticating = false;
            self.lock_attempts += 1;
            self.lock_failure = Some(format!("Authentication failed ({})", self.lock_attempts));
            return;
        }
        // Keep requesting surfaces until the backend sends unlock_and_destroy.
        let _ = self.shell_events.send(ShellEvent::UnlockRequested);
    }

    fn reset_lock_auth(&mut self) {
        self.lock_password.clear();
        self.lock_authenticating = false;
        self.lock_failure = None;
        self.lock_attempts = 0;
    }

    /// Re-run the wallpaper colour bake (QML `wallpaper update`).
    pub fn request_wallpaper_rebake(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_wallpaper_bake(self.core.clone(), tx);
        self.wallpaper_rx = Some(rx);
    }

    pub fn paint_surface(&mut self, kind: SurfaceKind, ui: &mut Ui, output: &str) {
        // Per-viewport repaint pacing (the host also polls timers).
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        match kind {
            SurfaceKind::Wallpaper => wallpaper::paint(self, ui, ui.max_rect()),
            SurfaceKind::Bar => bar::paint(self, ui, output),
            SurfaceKind::PerfTooltip => panels::paint_perf_tooltip(self, ui),
            SurfaceKind::Panels => panels::paint(self, ui),
            SurfaceKind::Launcher => panels::launcher::paint(self, ui, ui.max_rect()),
            SurfaceKind::Toasts => toasts::paint(self, ui, ui.max_rect()),
            SurfaceKind::LockMain => panels::lock::paint(self, ui, ui.max_rect(), true),
            SurfaceKind::LockDark => panels::lock::paint(self, ui, ui.max_rect(), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn performance_hover_never_requests_a_panel_but_clicking_does() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = ShellApp::new(Arc::new(Core::new()), Tokens::shell(true), tx);
        let outputs = [OutputSnap {
            name: "test".into(),
            logical_size: (1920, 1080),
            scale: 1,
        }];
        let overlays = |app: &ShellApp| {
            app.desired_surfaces(&outputs)
                .into_iter()
                .map(|s| s.kind)
                .filter(|k| matches!(k, SurfaceKind::PerfTooltip | SurfaceKind::Panels))
                .collect::<Vec<_>>()
        };
        app.perf_tooltip = true;
        assert_eq!(overlays(&app), [SurfaceKind::PerfTooltip]);
        app.open_performance = true;
        assert_eq!(overlays(&app), [SurfaceKind::Panels]);
        app.perf_tooltip = false;
        assert_eq!(overlays(&app), [SurfaceKind::Panels]);
        app.open_performance = false;
        assert!(overlays(&app).is_empty());
    }

    #[test]
    fn lock_surfaces_survive_until_backend_release_and_old_pam_is_ignored() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = ShellApp::new(Arc::new(Core::new()), Tokens::shell(true), tx);
        let outputs = [OutputSnap {
            name: "test".into(),
            logical_size: (0, 0),
            scale: 1,
        }];
        let has_main = |app: &ShellApp| {
            app.desired_surfaces(&outputs)
                .iter()
                .any(|s| s.kind == SurfaceKind::LockMain)
        };
        app.lock().unwrap();
        assert_eq!(rx.try_recv(), Ok(ShellEvent::LockRequested));
        assert_eq!(app.lock_state(), LockState::Locking);
        assert!(has_main(&app));
        assert!(app.lock().is_err());
        app.lock_ended();
        assert!(!has_main(&app));
        app.lock().unwrap();
        app.lock_confirmed();
        let old = app.lock_epoch;
        app.lock_authenticating = true;
        app.lock_ended();
        app.lock().unwrap();
        app.lock_confirmed();
        assert_eq!(rx.try_iter().count(), 2);
        app.lock_authenticating = true;
        app.apply_pam(old, Ok(()));
        app.apply_pam(old, Err("stale".into()));
        assert!(app.lock_authenticating && rx.try_recv().is_err());
        app.apply_pam(app.lock_epoch, Err("rejected".into()));
        assert!(!app.lock_authenticating && rx.try_recv().is_err());
        app.lock_authenticating = true;
        app.apply_pam(app.lock_epoch, Ok(()));
        assert_eq!(rx.try_recv(), Ok(ShellEvent::UnlockRequested));
        assert!(has_main(&app));
        app.lock_ended();
        assert!(!has_main(&app));
    }
}
