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

    /// Begin locking. Returns the QML IPC strings: "ok" when the lock
    /// engaged, "already-locked" when it was already active.
    pub fn lock(&mut self) -> String {
        if self.locked {
            return "already-locked".to_string();
        }
        self.reset_lock_auth();
        self.locked = true;
        let _ = self.shell_events.send(ShellEvent::LockRequested);
        self.generation += 1;
        "ok".to_string()
    }

    /// Unauthenticated unlock hatch (IPC/TTY recovery, as in QML).
    pub fn unlock(&mut self) {
        if !self.locked {
            return;
        }
        self.locked = false;
        self.reset_lock_auth();
        let _ = self.shell_events.send(ShellEvent::UnlockRequested);
        self.generation += 1;
    }

    /// PAM success path: unlock and tell the backend to release the
    /// session lock protocol object.
    pub(crate) fn finish_unlock(&mut self) {
        self.locked = false;
        self.reset_lock_auth();
        let _ = self.shell_events.send(ShellEvent::UnlockRequested);
    }

    fn reset_lock_auth(&mut self) {
        self.lock_password.clear();
        self.lock_authenticating = false;
        self.lock_failure = None;
        self.lock_attempts = 0;
    }

    pub fn lock_status(&self) -> String {
        if self.locked {
            "locked".to_string()
        } else {
            "unlocked".to_string()
        }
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
            // Panels/launcher/toasts/lock arrive in their own
            // milestones; the kinds exist so the host plumbing is final.
            SurfaceKind::Panels => panels::paint(self, ui),
            SurfaceKind::Launcher => panels::launcher::paint(self, ui, ui.max_rect()),
            SurfaceKind::Toasts => toasts::paint(self, ui, ui.max_rect()),
            SurfaceKind::LockMain => panels::lock::paint(self, ui, ui.max_rect(), true),
            SurfaceKind::LockDark => panels::lock::paint(self, ui, ui.max_rect(), false),
        }
    }
}
