use super::*;

impl ShellApp {
    pub fn new(core: Arc<Core>, tokens: Tokens, shell_events: Sender<ShellEvent>) -> Self {
        let hypr_rx = zerodyne_core::hyprland::subscribe_events().ok();
        let (wallpaper_tx, wallpaper_rx) = std::sync::mpsc::channel();
        spawn_wallpaper_bake(core.clone(), wallpaper_tx);
        let (worker_tx, worker_rx) = std::sync::mpsc::channel();
        let (bluez_tx, bluez_rx) = std::sync::mpsc::channel();
        let bluez_handle = Some(zerodyne_core::bluez::spawn_monitor(bluez_tx));
        let (notif_tx, notif_rx) = std::sync::mpsc::channel();
        let notif_handle = Some(zerodyne_core::notifications::spawn_server(notif_tx));
        let (tray_tx, tray_rx) = std::sync::mpsc::channel();
        let tray_handle = Some(zerodyne_core::tray::spawn(tray_tx));
        let now = Instant::now();
        let mut app = Self {
            core,
            shell_events,
            launcher_open: false,
            lock_state: LockState::Unlocked,
            lock_epoch: 0,
            lock_password: String::new(),
            lock_authenticating: false,
            lock_failure: None,
            lock_attempts: 0,
            pam_configured: zerodyne_core::pam::configured(),
            tokens,
            icons: IconCache::default(),
            hypr: HyprSnapshot::default(),
            calendar_open: false,
            wallpaper_svg: None,
            wallpaper_texture: None,
            hypr_rx,
            wallpaper_rx: Some(wallpaper_rx),
            next_hypr_refresh: now,
            worker_tx,
            worker_rx,
            in_flight_status: HashSet::new(),
            in_flight_exec: HashSet::new(),
            exec_counter: 0,
            // Bar poll phases mirror the QML PolledTimers:
            // audio phase 0, network 1700ms, performance 3400ms.
            audio_due: now,
            network_due: now + Duration::from_millis(1700),
            perf_due: now + Duration::from_millis(3400),
            audio_panel_due: now,
            network_panel_due: now,
            wifi_scan_due: now,
            perf_panel_due: now,
            usage_due: now,
            usage: None,
            audio: None,
            link: None,
            perf: None,
            gpu: None,
            wifi_networks: Vec::new(),
            wifi_scanning: false,
            band: None,
            bt_powered: false,
            bt_connected_count: 0,
            bt_available: false,
            bt_discovering: false,
            bt_devices: Vec::new(),
            bluez_handle,
            bluez_rx,
            bt_owes_discovery: false,
            bt_stop_attempts: 0,
            bt_scan_due: now,
            bt_stop_due: now,
            open_audio: false,
            open_network: false,
            open_bluetooth: false,
            open_qr: false,
            open_performance: false,
            open_power: false,
            tray_menu_open: false,
            was_open_network: false,
            was_open_audio: false,
            was_open_performance: false,
            was_open_bluetooth: false,
            was_open_qr: false,
            audio_panel_error: None,
            network_error: None,
            network_prompt_for: None,
            network_prompt_text: String::new(),
            network_busy: false,
            drop_stale_use: false,
            qr: None,
            qr_loading: false,
            qr_error: None,
            bt_error: None,
            bt_pending: HashMap::new(),
            perf_error: None,
            perf_tooltip: false,
            bar_rects: BarRects::default(),
            wheel_acc_out: 0.0,
            wheel_acc_mic: 0.0,
            generation: 0,
            launcher_query: String::new(),
            launcher_selected: 0,
            launcher_index: None,
            launcher_opened_at: None,
            tray_menu_opened_at: None,
            launcher_rx: None,
            launcher_focus_pending: false,
            launcher_save_due: None,
            hover_armed: false,
            hover_anchor: None,
            icon_textures: HashMap::new(),
            notifications: Vec::new(),
            notif_rx,
            notif_handle,
            notif_hovered: None,
            last_logic_at: now,
            toasts_rects: Vec::new(),
            tray_items: Vec::new(),
            tray_rx,
            tray_handle,
            tray_menu: None,
            tray_menu_rx: None,
            tray_menu_pending: None,
            tray_submenu_rx: None,
            tray_submenu_pending: None,
            tray_menu_cache: HashMap::new(),
            tray_menu_pending_open: false,
            tray_prefetch_inflight: Vec::new(),
            tray_menu_scroll: 0.0,
            prev_open_flags: [false; 8],
            last_minute: None,
            scroll_audio_out: 0.0,
            scroll_audio_in: 0.0,
            scroll_wifi: 0.0,
            scroll_bt: 0.0,
        };
        app.refresh_hypr();
        // Preload desktop entries (like QML's DesktopEntries
        // singleton, scanned at startup) so the first launcher
        // open is instant; later opens refresh in the background.
        app.spawn_launcher_reload();
        // Warm the wifi scan cache in the background so the first
        // panel open already has a populated list (the scan itself
        // takes seconds; the QML daemon had the same cold start).
        app.wifi_scanning = true;
        app.request_status(worker::SourceKey::WifiScan);
        app
    }

    fn refresh_hypr(&mut self) {
        let old = (
            self.hypr.monitors.clone(),
            self.hypr.workspaces.clone(),
            self.hypr.clients.clone(),
        );
        if let Ok(monitors) = zerodyne_core::hyprland::monitors() {
            self.hypr.monitors = monitors;
        }
        if let Ok(workspaces) = zerodyne_core::hyprland::workspaces() {
            self.hypr.workspaces = workspaces;
        }
        if let Ok(clients) = zerodyne_core::hyprland::clients() {
            self.hypr.clients = clients;
        }
        if old.0 != self.hypr.monitors
            || old.1 != self.hypr.workspaces
            || old.2 != self.hypr.clients
        {
            self.generation += 1;
        }
    }

    pub fn has_active_animation(&self) -> bool {
        self.notifications
            .iter()
            .any(|n| n.born.elapsed() < Duration::from_millis(250))
    }

    /// Drain worker/event channels and advance timers. Called by the
    /// host before every paint; never blocks (socket queries to
    /// Hyprland are the only synchronous work, and they are brief).
    pub fn logic(&mut self, ctx: &Context) {
        let mut hypr_changed = false;
        if let Some(rx) = &self.hypr_rx {
            while rx.try_recv().is_ok() {
                hypr_changed = true;
            }
        }
        if let Some(rx) = &self.wallpaper_rx
            && let Ok(svg) = rx.try_recv()
        {
            self.wallpaper_svg = Some(svg);
            self.wallpaper_texture = None;
            self.generation += 1;
        }
        let now_parts = zerodyne_core::clock::now();
        let minute = (
            now_parts.year,
            now_parts.month,
            now_parts.day,
            now_parts.minute,
        );
        if self.last_minute != Some(minute) {
            self.last_minute = Some(minute);
            self.generation += 1;
        }
        let now = Instant::now();
        if hypr_changed || now >= self.next_hypr_refresh {
            self.refresh_hypr();
            self.next_hypr_refresh = now + Duration::from_secs(1);
        }
        self.logic_polls();
        self.logic_notifications();
        self.logic_tray();
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    /// When the host should next wake us even without input.
    pub fn next_poll_due(&self) -> Instant {
        self.next_hypr_refresh.min(self.next_worker_due())
    }

    pub fn desired_surfaces(&self, outputs: &[OutputSnap]) -> Vec<DesiredSurface> {
        let mut desired: Vec<DesiredSurface> = Vec::new();
        for output in outputs {
            desired.push(DesiredSurface {
                kind: SurfaceKind::Wallpaper,
                output: output.name.clone(),
            });
        }
        let bar_screen = self.hypr.bar_screen_name(outputs);
        if let Some(bar_screen) = &bar_screen {
            desired.push(DesiredSurface {
                kind: SurfaceKind::Bar,
                output: bar_screen.clone(),
            });
        }
        // A hover must never request the interactive fullscreen panel scrim.
        if self.perf_tooltip
            && !self.open_performance
            && let Some(output) = &bar_screen
        {
            desired.push(DesiredSurface {
                kind: SurfaceKind::PerfTooltip,
                output: output.clone(),
            });
        }
        let any_panel = self.calendar_open
            || self.open_audio
            || self.open_network
            || self.open_bluetooth
            || self.open_qr
            || self.open_performance
            || self.open_power
            || self.tray_menu_open;
        if any_panel && let Some(bar_screen) = &bar_screen {
            desired.push(DesiredSurface {
                kind: SurfaceKind::Panels,
                output: bar_screen.clone(),
            });
        }
        if !self.notifications.is_empty()
            && let Some(bar_screen) = &bar_screen
        {
            desired.push(DesiredSurface {
                kind: SurfaceKind::Toasts,
                output: bar_screen.clone(),
            });
        }
        if self.launcher_open
            && let Some(active) = self.hypr.active_screen_name(outputs)
        {
            desired.push(DesiredSurface {
                kind: SurfaceKind::Launcher,
                output: active,
            });
        }
        if self.lock_state != LockState::Unlocked {
            // Main output = first with strictly-largest pixel area.
            let mut main_name: Option<String> = None;
            let mut main_area = 0u64;
            for output in outputs {
                let area = output.logical_size.0 as u64 * output.logical_size.1 as u64;
                if main_name.is_none() || area > main_area {
                    main_area = area;
                    main_name = Some(output.name.clone());
                }
            }
            for output in outputs {
                desired.push(DesiredSurface {
                    kind: if Some(&output.name) == main_name.as_ref() {
                        SurfaceKind::LockMain
                    } else {
                        SurfaceKind::LockDark
                    },
                    output: output.name.clone(),
                });
            }
        }
        desired
    }
}
