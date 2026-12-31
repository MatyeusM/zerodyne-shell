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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
    Unlocked,
    Locking,
    Locked,
}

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
    PerfTooltip,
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
    pub(crate) lock_state: LockState,
    lock_epoch: u64,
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
    usage_due: Instant,
    usage: Option<panels::performance::Usage>,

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
    /// Perf indicator hovered this frame (dedicated input-transparent surface).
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

mod lifecycle;

mod control;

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
        app.lock_state = LockState::Locked;
        app.perf_tooltip = true;

        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        for kind in [
            SurfaceKind::Wallpaper,
            SurfaceKind::Bar,
            SurfaceKind::PerfTooltip,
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
