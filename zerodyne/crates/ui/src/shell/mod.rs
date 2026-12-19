//! Shell application state and surface painting.
//!
//! `ShellApp` owns everything the views need: Hyprland snapshot,
//! per-module data (filled by worker events in later milestones),
//! panel open state, and the wallpaper. Slow work runs on worker
//! threads (`worker.rs` in later milestones) and is applied here in
//! `logic()` before painting — the Aperture pattern.
//!
//! Surfaces are declared, not owned: `desired_surfaces` lists what
//! should exist per output; the host backend creates/destroys real
//! layer surfaces to match.

pub mod bar;
pub mod border;
pub mod indicators;
pub mod model;
pub mod notifications;
pub mod panels;
pub mod poll;
pub mod toasts;
pub mod wallpaper;
pub mod widgets;
pub mod worker;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use egui::{Context, Pos2, Rect, TextureHandle, Ui, Vec2};
use zerodyne_core::Core;
use zerodyne_core::hyprland::{ClientInfo, HyprEvent, MonitorInfo, WorkspaceInfo};

use crate::icons::IconCache;
use crate::theme::Tokens;

/// Events the app sends back to the host backend (things only the
/// backend can do: session lock today, more later).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    LockRequested,
    UnlockRequested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    Wallpaper,
    Bar,
    Panels,
    Launcher,
    Toasts,
    LockMain,
    LockDark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSnap {
    pub name: String,
    pub logical_size: (u32, u32),
    pub scale: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredSurface {
    pub kind: SurfaceKind,
    pub output: String,
}

#[derive(Debug, Default)]
pub struct HyprSnapshot {
    pub monitors: Vec<MonitorInfo>,
    pub workspaces: Vec<WorkspaceInfo>,
    pub clients: Vec<ClientInfo>,
}

impl HyprSnapshot {
    pub fn focused_monitor_name(&self) -> Option<String> {
        self.monitors
            .iter()
            .find(|m| m.focused)
            .map(|m| m.name.clone())
    }

    /// The bar's home output: first output without a real-fullscreen
    /// client on its active workspace; `None` when every output is
    /// fullscreen (the bar unmaps instead of covering a fullscreen app).
    pub fn bar_screen_name(&self, outputs: &[OutputSnap]) -> Option<String> {
        for output in outputs {
            let fullscreen = self
                .monitors
                .iter()
                .find(|m| m.name == output.name)
                .is_some_and(|m| zerodyne_core::hyprland::has_real_fullscreen(m, &self.clients));
            if !fullscreen {
                return Some(output.name.clone());
            }
        }
        None
    }

    /// Where floating dialogs open: focused monitor, else the bar's
    /// screen, else the first output.
    pub fn active_screen_name(&self, outputs: &[OutputSnap]) -> Option<String> {
        if let Some(focused) = self.focused_monitor_name()
            && outputs.iter().any(|o| o.name == focused)
        {
            return Some(focused);
        }
        self.bar_screen_name(outputs)
            .or_else(|| outputs.first().map(|o| o.name.clone()))
    }
}

/// Optimistic bluetooth action state shown on device rows
/// (`BluetoothPanel.qml` pending labels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtPending {
    Connecting,
    Disconnecting,
    Forgetting,
}

impl BtPending {
    pub fn label(self) -> &'static str {
        match self {
            BtPending::Connecting => "Connecting…",
            BtPending::Disconnecting => "Disconnecting…",
            BtPending::Forgetting => "Forgetting…",
        }
    }
}

/// Last measured bar segment rects (surface-local points), filled by
/// the bar paint and read by the panel paint for anchoring.
#[derive(Debug, Clone, Copy)]
pub struct BarRects {
    pub clock: Rect,
    pub audio: Rect,
    pub connectivity: Rect,
    pub perf: Rect,
    pub tray: Rect,
    pub power: Rect,
}

impl Default for BarRects {
    fn default() -> Self {
        let zero = Rect::from_min_size(Pos2::ZERO, Vec2::ZERO);
        Self {
            clock: zero,
            audio: zero,
            connectivity: zero,
            perf: zero,
            tray: zero,
            power: zero,
        }
    }
}

/// (bus name, menu object path) identifying one item's menu.
pub type TrayMenuKey = (String, String);
/// Reply channel for async dbusmenu level fetches.
pub type MenuFetchReceiver = Receiver<Result<Vec<zerodyne_core::tray::MenuEntry>, String>>;

/// Open tray-menu state: a stack of dbusmenu levels.
#[derive(Debug, Clone)]
pub struct TrayMenuState {
    pub bus: String,
    pub item_path: String,
    pub menu_path: String,
    pub title: String,
    pub levels: Vec<Vec<zerodyne_core::tray::MenuEntry>>,
    pub stack_labels: Vec<String>,
}

impl TrayMenuState {
    pub fn current(&self) -> &[zerodyne_core::tray::MenuEntry] {
        self.levels.last().map(|l| l.as_slice()).unwrap_or(&[])
    }
    pub fn depth(&self) -> usize {
        self.levels.len()
    }
}

pub struct ShellApp {
    pub core: Arc<Core>,
    pub shell_events: Sender<ShellEvent>,
    pub launcher_open: bool,

    // Session lock state (shared across all lock surfaces).
    pub locked: bool,
    pub lock_password: String,
    pub lock_authenticating: bool,
    pub lock_failure: Option<String>,
    pub lock_attempts: u32,
    pub pam_configured: bool,
    pub tokens: Tokens,
    pub icons: IconCache,
    pub hypr: HyprSnapshot,
    pub calendar_open: bool,
    pub wallpaper_svg: Option<String>,
    pub wallpaper_texture: Option<(u32, TextureHandle)>,
    hypr_rx: Option<Receiver<HyprEvent>>,
    wallpaper_rx: Option<Receiver<String>>,
    next_hypr_refresh: Instant,

    // Workers (see poll.rs / worker.rs).
    pub worker_tx: Sender<worker::WorkerEvent>,
    pub(crate) worker_rx: Receiver<worker::WorkerEvent>,
    pub(crate) in_flight_status: HashSet<worker::SourceKey>,
    pub(crate) in_flight_exec: HashSet<worker::ExecArea>,
    pub(crate) exec_counter: u64,
    audio_due: Instant,
    network_due: Instant,
    perf_due: Instant,
    audio_panel_due: Instant,
    network_panel_due: Instant,
    wifi_scan_due: Instant,
    perf_panel_due: Instant,

    // Monitor snapshots (None = disconnected/unknown, as in QML).
    pub audio: Option<model::AudioView>,
    pub link: Option<model::LinkView>,
    pub perf: Option<model::PerformanceView>,
    pub gpu: Option<model::GpuView>,
    pub wifi_networks: Vec<model::WifiNetwork>,
    pub wifi_scanning: bool,
    pub band: Option<model::BandView>,
    pub bt_powered: bool,
    pub bt_connected_count: i32,
    pub bt_available: bool,
    pub bt_discovering: bool,
    pub bt_devices: Vec<zerodyne_core::bluez::BtDevice>,
    pub bluez_handle: Option<zerodyne_core::bluez::BluezHandle>,
    bluez_rx: Receiver<zerodyne_core::bluez::BluezSnapshot>,
    bt_owes_discovery: bool,
    bt_stop_attempts: u8,
    bt_scan_due: Instant,
    bt_stop_due: Instant,

    // Panel open state.
    pub open_audio: bool,
    pub open_network: bool,
    pub open_bluetooth: bool,
    pub open_qr: bool,
    pub open_performance: bool,
    pub open_power: bool,
    pub tray_menu_open: bool,
    was_open_network: bool,
    was_open_audio: bool,
    was_open_performance: bool,
    was_open_bluetooth: bool,
    was_open_qr: bool,

    // Panel data/errors.
    pub audio_panel_error: Option<String>,
    pub network_error: Option<String>,
    pub network_prompt_for: Option<String>,
    pub network_prompt_text: String,
    pub network_busy: bool,
    pub(crate) drop_stale_use: bool,
    pub qr: Option<model::QrView>,
    pub qr_loading: bool,
    pub qr_error: Option<String>,
    pub bt_error: Option<String>,
    pub bt_pending: HashMap<String, (BtPending, Instant)>,
    pub perf_error: Option<String>,
    /// Perf indicator hovered this frame (tooltip on Panels surface).
    pub perf_tooltip: bool,

    // Bar geometry + interaction scratch state.
    pub bar_rects: BarRects,
    pub wheel_acc_out: f32,
    pub wheel_acc_mic: f32,
    /// Bumped whenever applied state changes; the host re-renders a
    /// surface only when this moves (idle shells render ~0 fps).
    pub generation: u64,

    // Launcher state.
    pub launcher_query: String,
    pub launcher_selected: usize,
    launcher_index: Option<zerodyne_core::desktop::LauncherIndex>,
    launcher_opened_at: Option<Instant>,
    pub tray_menu_opened_at: Option<Instant>,
    launcher_rx: Option<Receiver<Vec<zerodyne_core::desktop::DesktopEntry>>>,
    launcher_focus_pending: bool,
    launcher_save_due: Option<Instant>,
    hover_armed: bool,
    hover_anchor: Option<Pos2>,
    icon_textures: HashMap<String, TextureHandle>,

    // Notifications store + toasts.
    pub notifications: Vec<notifications::StoredNotification>,
    notif_rx: Receiver<zerodyne_core::notifications::NotificationEvent>,
    notif_handle: Option<zerodyne_core::notifications::NotificationHandle>,
    pub notif_hovered: Option<u32>,
    last_logic_at: Instant,
    pub toasts_rects: Vec<Rect>,

    // Tray (StatusNotifier) state.
    pub tray_items: Vec<zerodyne_core::tray::TrayItem>,
    tray_rx: Receiver<zerodyne_core::tray::TraySnapshot>,
    tray_handle: Option<zerodyne_core::tray::TrayHandle>,
    pub tray_menu: Option<TrayMenuState>,
    tray_menu_rx: Option<Receiver<Result<Vec<zerodyne_core::tray::MenuEntry>, String>>>,
    tray_menu_pending: Option<(String, String, String, String)>,
    tray_submenu_rx: Option<Receiver<Result<Vec<zerodyne_core::tray::MenuEntry>, String>>>,
    tray_submenu_pending: Option<(i32, String, usize)>,
    /// Stale-while-revalidate menu cache, keyed by (bus, menu_path)
    /// then parent entry id (0 = root level).
    pub tray_menu_cache:
        HashMap<(String, String), HashMap<i32, Vec<zerodyne_core::tray::MenuEntry>>>,
    tray_menu_pending_open: bool,
    tray_prefetch_inflight: Vec<(TrayMenuKey, MenuFetchReceiver)>,
    pub tray_menu_scroll: f32,
    /// Panel-open flags as of the last panels paint (exclusivity).
    prev_open_flags: [bool; 8],
    last_minute: Option<(i32, u32, u32, u32)>,
    pub scroll_audio_out: f32,
    pub scroll_audio_in: f32,
    pub scroll_wifi: f32,
    pub scroll_bt: f32,
}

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
            locked: false,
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
        let any_panel = self.calendar_open
            || self.open_audio
            || self.open_network
            || self.open_bluetooth
            || self.open_qr
            || self.open_performance
            || self.open_power
            || self.perf_tooltip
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
        if self.locked {
            // Main output = first with strictly-largest pixel area.
            let mut main_name: Option<String> = None;
            let mut main_area = 0u64;
            for output in outputs {
                let area = output.logical_size.0 as u64 * output.logical_size.1 as u64;
                if area > main_area {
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

    fn spawn_launcher_reload(&mut self) {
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

/// Bake the brand-coloured crystal SVG on a worker thread and send
/// the SVG text back (the UI thread never touches the filesystem).
/// Wall-clock milliseconds for cross-thread timing logs.
pub(crate) fn timing_now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn spawn_wallpaper_bake(core: Arc<Core>, tx: std::sync::mpsc::Sender<String>) {
    std::thread::spawn(move || {
        let hex = "#2bfdf4";
        if let Ok(result) = core.exec("wallpaper-color", &[hex.to_string()])
            && let Some(path) = result.message
            && let Ok(svg) = std::fs::read_to_string(&path)
        {
            let _ = tx.send(svg);
        }
    });
}

#[cfg(test)]
mod smoke_tests {
    use super::model::*;
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn paints_all_surfaces_with_fabricated_state() {
        let core = Arc::new(zerodyne_core::Core::new());
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = ShellApp::new(core, Tokens::shell(true), tx);

        app.hypr = HyprSnapshot {
            monitors: vec![zerodyne_core::hyprland::MonitorInfo {
                id: 0,
                name: "DP-2".into(),
                active_workspace: Some(zerodyne_core::hyprland::WorkspaceRef {
                    id: 1,
                    name: "1".into(),
                }),
                focused: true,
                ..Default::default()
            }],
            workspaces: vec![zerodyne_core::hyprland::WorkspaceInfo {
                id: 1,
                name: "1".into(),
                monitor_id: 0,
                windows: 2,
                active: true,
            }],
            clients: Vec::new(),
        };
        app.audio = Some(AudioView {
            volume_pct: 42,
            muted: false,
            volume_sink: Some("alsa_output.test".into()),
            sink: SinkInfo {
                name: "alsa_output.test".into(),
                description: "Test Sink".into(),
                class: "headphones".into(),
                bluetooth: false,
            },
            sinks: vec![SinkEntry {
                name: "alsa_output.test".into(),
                description: "Test Sink".into(),
                class: "headphones".into(),
                is_default: true,
                volume_pct: 42,
                ..Default::default()
            }],
            source: SourceInfo {
                name: "alsa_input.test".into(),
                description: "Test Mic".into(),
                class: "microphone".into(),
            },
            sources: vec![SourceEntry {
                name: "alsa_input.test".into(),
                description: "Test Mic".into(),
                class: "microphone".into(),
                index: 3,
                is_default: true,
            }],
            input_volume_pct: 80,
            input_muted: false,
        });
        app.link = Some(LinkView {
            link_type: "wifi".into(),
            ssid: Some("HomeWifi".into()),
            signal_pct: Some(75),
            freq_mhz: Some(5220),
            iface: "wlan0".into(),
            ip: Some("192.168.1.10".into()),
            gateway: Some("192.168.1.1".into()),
            internet_ping_avg_ms: Some(12.5),
            internet_loss_pct: 0,
            download_bps: 5_000_000.0,
            upload_bps: 1_000_000.0,
            rx_bytes: 1 << 20,
            tx_bytes: 1 << 19,
            ..Default::default()
        });
        app.wifi_networks = vec![
            WifiNetwork {
                ssid: "HomeWifi".into(),
                signal: 75,
                security: "wpa".into(),
                in_use: true,
                known: true,
                ..Default::default()
            },
            WifiNetwork {
                ssid: "CoffeeShop".into(),
                signal: 40,
                security: "open".into(),
                ..Default::default()
            },
        ];
        app.band = Some(BandView {
            band: "5".into(),
            available: vec!["2.4".into(), "5".into()],
            selected: "auto".into(),
        });
        app.perf = Some(PerformanceView {
            cpu_percent: 37.0,
            cpu_name: "Test CPU".into(),
            cpu_cores: 8,
            cpu_temp_c: Some(55.0),
            mem_percent: 50.0,
            mem_total_kb: 16_000_000,
            mem_avail_kb: 8_000_000,
            swap_total_kb: 4_000_000,
            swap_free_kb: 4_000_000,
        });
        app.gpu = Some(GpuView {
            name: "Test GPU".into(),
            util_pct: 12.0,
            temp_c: 48.0,
            power_w: 30.0,
            vram_pct: 25.0,
            vram_used_mb: 2048.0,
            vram_total_mb: 8192.0,
        });
        app.bt_available = true;
        app.bt_powered = true;
        app.bt_discovering = true;
        app.bt_connected_count = 1;
        app.bt_devices = vec![zerodyne_core::bluez::BtDevice {
            address: "AA:BB:CC:DD:EE:FF".into(),
            name: "Headphones".into(),
            icon: "audio-headphones".into(),
            connected: true,
            paired: true,
            bonded: true,
            trusted: true,
            battery_pct: Some(80),
        }];
        app.notifications = vec![
            notifications::StoredNotification {
                id: 1,
                app: "test-app".into(),
                summary: "Heads up".into(),
                body: "Something happened".into(),
                urgency: 1,
                expire_timeout_ms: 0,
                has_default: true,
                remaining: 1.0,
                born: std::time::Instant::now(),
            },
            notifications::StoredNotification {
                id: 2,
                app: String::new(),
                summary: "Critical thing".into(),
                body: String::new(),
                urgency: 2,
                expire_timeout_ms: 0,
                has_default: false,
                remaining: 1.0,
                born: std::time::Instant::now(),
            },
        ];
        app.tray_items = vec![zerodyne_core::tray::TrayItem {
            bus_name: ":1.99".into(),
            path: "/StatusNotifierItem".into(),
            id: "test".into(),
            title: "Test".into(),
            status: "Active".into(),
            ..Default::default()
        }];
        app.tray_menu_open = true;
        app.tray_menu = Some(super::TrayMenuState {
            bus: ":1.99".into(),
            item_path: "/StatusNotifierItem".into(),
            menu_path: "/MenuBar".into(),
            title: "Test".into(),
            levels: vec![vec![
                zerodyne_core::tray::MenuEntry {
                    id: 1,
                    label: "Open".into(),
                    enabled: true,
                    ..Default::default()
                },
                zerodyne_core::tray::MenuEntry {
                    separator: true,
                    ..Default::default()
                },
                zerodyne_core::tray::MenuEntry {
                    id: 2,
                    label: "Submenu".into(),
                    enabled: true,
                    has_children: true,
                    children: vec![zerodyne_core::tray::MenuEntry {
                        id: 3,
                        label: "Child".into(),
                        enabled: true,
                        checked: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ]],
            stack_labels: Vec::new(),
        });
        app.launcher_index = Some(zerodyne_core::desktop::LauncherIndex::new(
            vec![zerodyne_core::desktop::DesktopEntry {
                id: "test.desktop".into(),
                name: "Test App".into(),
                generic_name: "Tester".into(),
                comment: "A test application".into(),
                icon: "application-x-executable".into(),
                exec: "true".into(),
                keywords: Vec::new(),
                terminal: false,
                no_display: false,
                desktop_path: std::path::PathBuf::from("/test.desktop"),
            }],
            BTreeMap::new(),
        ));
        app.open_audio = true;
        app.open_network = true;
        app.open_bluetooth = true;
        app.open_performance = true;
        app.open_qr = true;
        app.qr = Some(model::QrView {
            ssid: "HomeWifi".into(),
            password: "secret".into(),
            size: 3,
            rows: vec!["101".into(), "010".into(), "111".into()],
            ..Default::default()
        });
        app.calendar_open = true;
        app.launcher_open = true;
        app.locked = true;
        app.perf_tooltip = true;

        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        for kind in [
            SurfaceKind::Wallpaper,
            SurfaceKind::Bar,
            SurfaceKind::Panels,
            SurfaceKind::Launcher,
            SurfaceKind::Toasts,
            SurfaceKind::LockMain,
            SurfaceKind::LockDark,
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(2560.0, 1440.0),
                )),
                time: Some(10.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.paint_surface(kind, ui, "DP-2"));
            let clipped = ctx.tessellate(out.shapes, out.pixels_per_point);
            out.textures_delta.clear();
            assert!(!clipped.is_empty(), "{kind:?} produced no primitives");
        }
        // Power panel (dimmed scrim path) separately.
        app.open_power = true;
        app.calendar_open = false;
        app.open_audio = false;
        app.open_network = false;
        app.open_bluetooth = false;
        app.open_performance = false;
        app.open_qr = false;
        app.tray_menu_open = false;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(2560.0, 1440.0),
            )),
            time: Some(11.0),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.paint_surface(SurfaceKind::Panels, ui, "DP-2")
        });
        let clipped = ctx.tessellate(out.shapes, out.pixels_per_point);
        out.textures_delta.clear();
        assert!(!clipped.is_empty(), "power panel produced no primitives");
    }
}

#[cfg(test)]
mod bar_logic_tests {
    use super::*;
    use zerodyne_core::hyprland::{ClientInfo, MonitorInfo, WorkspaceRef};

    fn outputs() -> Vec<OutputSnap> {
        vec![
            OutputSnap {
                name: "DP-2".into(),
                logical_size: (2560, 1440),
                scale: 1,
            },
            OutputSnap {
                name: "HDMI-A-1".into(),
                logical_size: (1080, 1920),
                scale: 1,
            },
        ]
    }

    fn snap(dp2_fullscreen: i64, hdmi_fullscreen: i64) -> HyprSnapshot {
        let mon = |id: i64, name: &str, ws: i64| MonitorInfo {
            id,
            name: name.to_string(),
            active_workspace: Some(WorkspaceRef {
                id: ws,
                name: ws.to_string(),
            }),
            ..Default::default()
        };
        let client = |monitor: i64, ws: i64, fullscreen: i64| ClientInfo {
            monitor,
            workspace: Some(WorkspaceRef {
                id: ws,
                name: ws.to_string(),
            }),
            fullscreen,
            ..Default::default()
        };
        HyprSnapshot {
            monitors: vec![mon(0, "DP-2", 1), mon(1, "HDMI-A-1", 2)],
            workspaces: Vec::new(),
            clients: vec![client(0, 1, dp2_fullscreen), client(1, 2, hdmi_fullscreen)],
        }
    }

    #[test]
    fn bar_stays_home_without_fullscreen() {
        assert_eq!(
            snap(0, 0).bar_screen_name(&outputs()).as_deref(),
            Some("DP-2")
        );
        // Maximized (1) does not move the bar.
        assert_eq!(
            snap(1, 0).bar_screen_name(&outputs()).as_deref(),
            Some("DP-2")
        );
    }

    #[test]
    fn bar_migrates_off_real_fullscreen() {
        assert_eq!(
            snap(2, 0).bar_screen_name(&outputs()).as_deref(),
            Some("HDMI-A-1")
        );
        assert_eq!(snap(2, 2).bar_screen_name(&outputs()), None);
    }
}
