//! Poll scheduling and worker-event application: the QML bar's
//! phased `PolledTimer`s (0 / 1700 / 3400 ms over 5000 ms) and the
//! per-panel cadences (3 s status, 15 s wifi scan), plus exec
//! completion routing. Single-flight: a source/area with work in
//! flight drops new requests, like the QML single `Process` per panel.

use std::time::{Duration, Instant};

use serde_json::Value;
use zerodyne_core::interaction::ResultData;

use super::model::{
    self, AudioView, BandView, GpuView, LinkView, PerformanceView, QrView, WifiScanView,
};
use super::worker::{ExecTag, SourceKey, WorkerEvent, spawn_exec, spawn_status};
use super::{BtPending, ShellApp, timing_now_ms};

impl ShellApp {
    pub(crate) fn request_status(&mut self, source: SourceKey) {
        if self.in_flight_status.insert(source) {
            spawn_status(self.core.clone(), self.worker_tx.clone(), source);
        }
    }

    /// Start an exec in `area`; returns false when the area is busy
    /// (the action is dropped, faithfully to the QML panels).
    pub(crate) fn request_exec(&mut self, tag: ExecTag, op: &str, args: &[String]) -> bool {
        let area = tag.area();
        if !self.in_flight_exec.insert(area) {
            return false;
        }
        self.exec_counter += 1;
        spawn_exec(
            self.core.clone(),
            self.worker_tx.clone(),
            tag,
            op.to_string(),
            args.to_vec(),
        );
        true
    }

    /// Drain finished worker jobs and run the poll scheduler.
    /// Called from `logic()` every frame; never blocks.
    pub(crate) fn logic_polls(&mut self) {
        let mut applied = false;
        while let Ok(event) = self.worker_rx.try_recv() {
            applied = true;
            match event {
                WorkerEvent::Status { source, result } => self.apply_status(source, result),
                WorkerEvent::Exec { tag, result } => self.apply_exec(tag, result),
                WorkerEvent::PamDone { result } => match result {
                    Ok(()) => {
                        eprintln!("zerodyne: lock pam: success");
                        self.finish_unlock();
                    }
                    Err(error) => {
                        // pam_strerror + code only (never the password).
                        eprintln!("zerodyne: lock pam: {error}");
                        self.lock_authenticating = false;
                        self.lock_attempts += 1;
                        self.lock_failure =
                            Some(format!("Authentication failed ({})", self.lock_attempts));
                    }
                },
            }
        }
        if applied {
            self.generation += 1;
        }
        while let Ok(snap) = self.bluez_rx.try_recv() {
            self.apply_bluez_snapshot(snap);
        }
        self.schedule_polls();
        self.logic_bluetooth();
        self.logic_launcher();
        self.logic_tray();
    }

    fn apply_bluez_snapshot(&mut self, snap: zerodyne_core::bluez::BluezSnapshot) {
        self.bt_available = snap.available;
        self.bt_powered = snap.powered;
        self.bt_discovering = snap.discovering;
        self.bt_connected_count = snap.devices.iter().filter(|d| d.connected).count() as i32;
        self.bt_devices = snap.devices;
        if !self.bt_discovering {
            self.bt_owes_discovery = false;
            self.bt_stop_attempts = 0;
        }
        self.reconcile_bt_pending();
        self.generation += 1;
    }

    fn reconcile_bt_pending(&mut self) {
        let now = Instant::now();
        self.bt_pending.retain(|address, (status, since)| {
            if now.duration_since(*since) > Duration::from_secs(20) {
                return false;
            }
            let device = self.bt_devices.iter().find(|d| &d.address == address);
            let done = match status {
                BtPending::Connecting => device.is_some_and(|d| d.connected),
                BtPending::Disconnecting => device.is_some_and(|d| !d.connected),
                BtPending::Forgetting => {
                    device.is_none_or(|d| !d.paired && !d.bonded && !d.trusted)
                }
            };
            !done
        });
    }

    /// Discovery ownership (BluetoothPanel.qml): while open, ensure
    /// discovery runs (1s checks); after close, stop it (max 3
    /// attempts) only if we started/adopted it.
    fn logic_bluetooth(&mut self) {
        let now = Instant::now();
        if self.open_bluetooth && now >= self.bt_scan_due {
            if self.bt_available && self.bt_powered {
                if !self.bt_discovering
                    && let Some(handle) = &self.bluez_handle
                {
                    handle.set_discovering(true);
                }
                self.bt_owes_discovery = true;
            }
            self.bt_scan_due = now + Duration::from_secs(1);
        }
        if !self.open_bluetooth && self.bt_owes_discovery && now >= self.bt_stop_due {
            if self.bt_available && self.bt_discovering {
                if self.bt_stop_attempts < 3 {
                    if let Some(handle) = &self.bluez_handle {
                        handle.set_discovering(false);
                    }
                    self.bt_stop_attempts += 1;
                }
            } else if !self.bt_discovering {
                self.bt_owes_discovery = false;
                self.bt_stop_attempts = 0;
            }
            self.bt_stop_due = now + Duration::from_secs(1);
        }
    }

    fn schedule_polls(&mut self) {
        let now = Instant::now();
        // Rising edges: fetching starts immediately on open; the
        // network panel also clears its transient error/prompt.
        if self.open_network && !self.was_open_network {
            self.network_error = None;
            self.network_prompt_for = None;
            self.network_prompt_text.clear();
            self.network_panel_due = now;
            self.wifi_scan_due = now;
            self.request_exec(ExecTag::NetworkBandGet, "wifi-band", &[]);
        }
        if self.open_audio && !self.was_open_audio {
            self.audio_panel_due = now;
        }
        if self.open_performance && !self.was_open_performance {
            self.perf_panel_due = now;
        }
        if self.open_bluetooth && !self.was_open_bluetooth {
            self.bt_scan_due = now;
        }
        if self.open_qr && !self.was_open_qr {
            self.qr = None;
            self.qr_error = None;
            self.qr_loading = true;
            self.request_exec(ExecTag::WifiQr, "wifi-qr", &[]);
        }
        self.was_open_qr = self.open_qr;
        self.was_open_network = self.open_network;
        self.was_open_audio = self.open_audio;
        self.was_open_performance = self.open_performance;
        self.was_open_bluetooth = self.open_bluetooth;

        if now >= self.audio_due {
            self.request_status(SourceKey::Audio);
            self.audio_due = now + Duration::from_millis(5000);
        }
        if now >= self.network_due {
            self.request_status(SourceKey::Network);
            self.network_due = now + Duration::from_millis(5000);
        }
        if now >= self.perf_due {
            self.request_status(SourceKey::Performance);
            self.request_status(SourceKey::Gpu);
            self.perf_due = now + Duration::from_millis(5000);
        }

        if self.open_audio && now >= self.audio_panel_due {
            self.request_status(SourceKey::Audio);
            self.audio_panel_due = now + Duration::from_millis(3000);
        }
        if self.open_network {
            if now >= self.network_panel_due {
                self.request_status(SourceKey::Network);
                self.network_panel_due = now + Duration::from_millis(3000);
            }
            if now >= self.wifi_scan_due {
                self.wifi_scanning = true;
                self.request_status(SourceKey::WifiScan);
                self.wifi_scan_due = now + Duration::from_millis(15000);
            }
        }
        if self.open_performance && now >= self.perf_panel_due {
            self.request_status(SourceKey::Performance);
            self.request_status(SourceKey::Gpu);
            self.perf_panel_due = now + Duration::from_millis(3000);
        }
    }

    /// The earliest time any poll/agent is due (host wake-up hint).
    /// Panel dues only count while their panel is open — a closed
    /// panel's due stays in the past and must not pin the host's
    /// wake-up to "already due".
    pub(crate) fn next_worker_due(&self) -> Instant {
        let mut dues = vec![self.audio_due, self.network_due, self.perf_due];
        if self.open_audio {
            dues.push(self.audio_panel_due);
        }
        if self.open_network {
            dues.push(self.network_panel_due);
            dues.push(self.wifi_scan_due);
        }
        if self.open_performance {
            dues.push(self.perf_panel_due);
        }
        dues.into_iter().min().unwrap_or_else(Instant::now)
    }

    fn apply_status(&mut self, source: SourceKey, result: Result<Value, String>) {
        self.in_flight_status.remove(&source);
        match source {
            SourceKey::Audio => match result {
                Ok(value) => {
                    self.audio = model::parse::<AudioView>(&value);
                    if self.open_audio {
                        self.audio_panel_error = None;
                    }
                }
                Err(error) => {
                    self.audio = None;
                    if self.open_audio {
                        self.audio_panel_error =
                            Some(nonempty(&error_text(&error), "audio unavailable"));
                    }
                }
            },
            SourceKey::Network => match result {
                Ok(value) => {
                    let link = model::parse::<LinkView>(&value).filter(|l| !l.link_type.is_empty());
                    self.link = link;
                }
                Err(_) => self.link = None,
            },
            SourceKey::WifiScan => {
                self.wifi_scanning = false;
                if let Ok(value) = result
                    && let Some(scan) = model::parse::<WifiScanView>(&value)
                {
                    self.apply_scan(scan);
                }
            }
            SourceKey::Performance => match result {
                Ok(value) => self.perf = model::parse::<PerformanceView>(&value),
                Err(error) => {
                    if self.open_performance {
                        self.perf_error =
                            Some(nonempty(&error_text(&error), "performance unavailable"));
                    }
                }
            },
            SourceKey::Gpu => {
                if let Ok(value) = result {
                    self.gpu = model::parse::<GpuView>(&value);
                }
            }
        }
    }

    fn apply_scan(&mut self, scan: WifiScanView) {
        let mut networks = scan.networks;
        if self.drop_stale_use {
            for network in &mut networks {
                network.in_use = false;
            }
            self.drop_stale_use = false;
        }
        self.wifi_networks = networks;
    }

    fn apply_exec(&mut self, tag: ExecTag, result: Result<ResultData, String>) {
        self.in_flight_exec.remove(&tag.area());
        match tag {
            ExecTag::AudioBarAfterPoll => {
                self.audio_due = Instant::now();
                self.request_status(SourceKey::Audio);
            }
            ExecTag::AudioPanel => {
                if let Err(error) = &result {
                    self.audio_panel_error = Some(error_text(error));
                }
                self.request_status(SourceKey::Audio);
            }
            ExecTag::NetworkConnect { ssid } => {
                self.network_busy = false;
                match result {
                    Ok(_) => {
                        self.network_prompt_for = None;
                        self.network_prompt_text.clear();
                        self.network_error = None;
                        self.request_status(SourceKey::Network);
                        self.rescan_wifi();
                    }
                    Err(error) => {
                        let detail = error_text(&error);
                        if detail == "need-password" {
                            self.network_prompt_for = Some(ssid.clone());
                            self.network_error = Some(format!("Password required for {ssid}"));
                        } else {
                            self.network_error = Some(detail);
                        }
                    }
                }
            }
            ExecTag::NetworkDisconnect => {
                self.network_busy = false;
                match result {
                    Ok(_) => {
                        self.clear_in_use();
                        self.drop_stale_use = true;
                        self.request_status(SourceKey::Network);
                        self.rescan_wifi();
                    }
                    Err(error) => {
                        self.network_error = Some(error_text(&error));
                        self.request_status(SourceKey::Network);
                    }
                }
            }
            ExecTag::NetworkForget { .. } => {
                self.network_busy = false;
                if let Err(error) = &result {
                    self.network_error = Some(error_text(error));
                }
                self.request_status(SourceKey::Network);
                self.rescan_wifi();
            }
            ExecTag::NetworkBandGet => {
                if let Ok(data) = result
                    && let Some(map) = data.data
                {
                    self.band = model::parse::<BandView>(&Value::Object(map));
                }
            }
            ExecTag::NetworkBandSet { .. } => {
                if let Err(error) = &result {
                    self.network_error = Some(error_text(error));
                }
                self.request_exec(ExecTag::NetworkBandGet, "wifi-band", &[]);
                self.request_status(SourceKey::Network);
            }
            ExecTag::NetworkRescan => {
                self.wifi_scanning = false;
                match result {
                    Ok(data) => {
                        if let Some(map) = data.data
                            && let Some(scan) = model::parse::<WifiScanView>(&Value::Object(map))
                        {
                            self.apply_scan(scan);
                        }
                    }
                    Err(_) => self.request_status(SourceKey::WifiScan),
                }
            }
            ExecTag::WifiQr => {
                self.qr_loading = false;
                match result {
                    Ok(data) => {
                        self.qr_error = None;
                        self.qr = data
                            .data
                            .and_then(|map| model::parse::<QrView>(&Value::Object(map)));
                    }
                    Err(error) => {
                        self.qr = None;
                        self.qr_error = Some(error_text(&error));
                    }
                }
            }
            ExecTag::BluetoothPower => {
                if let Err(error) = &result {
                    self.bt_error = Some(error_text(error));
                }
            }
            ExecTag::BluetoothDevice { action: _, address } => {
                if let Err(error) = &result {
                    self.bt_pending.remove(&address);
                    self.bt_error = Some(error_text(error));
                }
                // Ok: best-effort op; live BlueZ snapshots reconcile
                // the pending label (see reconcile_bt_pending).
            }
            ExecTag::Power { .. } => {}
        }
    }

    fn clear_in_use(&mut self) {
        for network in &mut self.wifi_networks {
            network.in_use = false;
        }
    }

    fn rescan_wifi(&mut self) {
        self.wifi_scanning = true;
        self.request_exec(ExecTag::NetworkRescan, "wifi-scan", &["rescan".to_string()]);
    }
}

fn error_text(error: &str) -> String {
    model::error_text(error)
}

fn nonempty(text: &str, fallback: &str) -> String {
    if text.is_empty() || text == "command failed" {
        fallback.to_string()
    } else {
        text.to_string()
    }
}

impl ShellApp {
    /// Drain tray snapshots + menu fetch replies.
    pub(crate) fn logic_tray(&mut self) {
        while let Ok(snap) = self.tray_rx.try_recv() {
            self.tray_items = snap.items;
            self.generation += 1;
            self.prefetch_tray_menus();
        }
        // Drain background root-menu prefetches into the cache.
        let mut i = 0;
        while i < self.tray_prefetch_inflight.len() {
            match self.tray_prefetch_inflight[i].1.try_recv() {
                Ok(Ok(entries)) => {
                    let (key, _) = self.tray_prefetch_inflight.remove(i);
                    self.tray_menu_cache
                        .entry(key)
                        .or_default()
                        .insert(0, entries);
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.tray_prefetch_inflight.remove(i);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
            }
        }
        // Submenu level replies: replace the displayed level when
        // the fresh fetch differs; keep it when identical.
        if let Some(rx) = &self.tray_submenu_rx
            && let Ok(result) = rx.try_recv()
        {
            self.tray_submenu_rx = None;
            if let Some((parent_id, label, depth)) = self.tray_submenu_pending.take() {
                let entries = result.unwrap_or_default();
                let key = self
                    .tray_menu
                    .as_ref()
                    .map(|s| (s.bus.clone(), s.menu_path.clone()));
                if let Some(key) = key {
                    self.tray_menu_cache
                        .entry(key)
                        .or_default()
                        .insert(parent_id, entries.clone());
                    if let Some(state) = &mut self.tray_menu {
                        if depth < state.levels.len() {
                            if state.levels[depth] != entries {
                                state.levels[depth] = entries;
                                self.generation += 1;
                            }
                        } else if depth == state.levels.len() {
                            state.levels.push(entries);
                            state.stack_labels.push(label);
                            self.tray_menu_scroll = 0.0;
                            self.generation += 1;
                        }
                        // depth > len: user backed out meanwhile; drop.
                    }
                }
            }
        }
        // Root replies: same stale-while-revalidate policy.
        if let Some(rx) = &self.tray_menu_rx
            && let Ok(result) = rx.try_recv()
        {
            self.tray_menu_rx = None;
            if let Some((bus, item_path, menu_path, title)) = self.tray_menu_pending.take() {
                let entries = result.unwrap_or_default();
                self.tray_menu_cache
                    .entry((bus.clone(), menu_path.clone()))
                    .or_default()
                    .insert(0, entries.clone());
                let showing_same = self
                    .tray_menu
                    .as_ref()
                    .is_some_and(|s| s.bus == bus && s.menu_path == menu_path);
                if showing_same {
                    if let Some(state) = &mut self.tray_menu
                        && state.levels.first().is_some_and(|cur| *cur != entries)
                    {
                        state.levels[0] = entries;
                        self.generation += 1;
                    }
                    // Identical elements in identical order: keep the
                    // displayed copy untouched (no flicker/repaint).
                } else if self.tray_menu_pending_open {
                    self.tray_menu = Some(super::TrayMenuState {
                        bus,
                        item_path,
                        menu_path,
                        title,
                        levels: vec![entries],
                        stack_labels: Vec::new(),
                    });
                    self.tray_menu_open = true;
                    self.tray_menu_scroll = 0.0;
                    self.generation += 1;
                }
                self.tray_menu_pending_open = false;
            }
        }
    }

    /// Begin opening an item's dbusmenu. A cached level (from a
    /// previous open) is displayed immediately while the fresh
    /// fetch runs in the background (stale-while-revalidate).
    /// Tray-icon menu click: another item's menu replaces the open
    /// one; the same item's menu toggles closed.
    pub(crate) fn toggle_tray_menu(&mut self, item: &zerodyne_core::tray::TrayItem) {
        let showing_this = self.tray_menu_open
            && self
                .tray_menu
                .as_ref()
                .is_some_and(|s| s.bus == item.bus_name && s.item_path == item.path);
        if showing_this {
            self.tray_menu_open = false;
            self.tray_menu = None;
            self.tray_menu_opened_at = None;
        } else {
            self.open_tray_menu(item);
        }
    }

    pub(crate) fn open_tray_menu(&mut self, item: &zerodyne_core::tray::TrayItem) {
        self.tray_menu_opened_at = Some(Instant::now());
        eprintln!(
            "zerodyne: timing tray click t={} item={}",
            timing_now_ms(),
            item.title
        );
        let (Some(handle), Some(menu_path)) = (&self.tray_handle, &item.menu_path) else {
            return;
        };
        let bus = item.bus_name.clone();
        let menu_path = menu_path.clone();
        let title = if item.title.is_empty() {
            item.id.clone()
        } else {
            item.title.clone()
        };
        let cached = self
            .tray_menu_cache
            .get(&(bus.clone(), menu_path.clone()))
            .and_then(|levels| levels.get(&0))
            .cloned();
        let (tx, rx) = std::sync::mpsc::channel();
        handle.fetch_menu(&bus, &menu_path, tx);
        self.tray_menu_rx = Some(rx);
        self.tray_menu_pending = Some((
            bus.clone(),
            item.path.clone(),
            menu_path.clone(),
            title.clone(),
        ));
        if let Some(entries) = cached {
            self.tray_menu = Some(super::TrayMenuState {
                bus,
                item_path: item.path.clone(),
                menu_path,
                title,
                levels: vec![entries],
                stack_labels: Vec::new(),
            });
            self.tray_menu_open = true;
            self.tray_menu_pending_open = false;
            self.tray_menu_scroll = 0.0;
            self.generation += 1;
        } else {
            self.tray_menu_pending_open = true;
        }
    }
}

impl ShellApp {
    /// Warm root-menu cache for items we have not fetched yet, so
    /// even the first open displays instantly (stale-while-
    /// revalidate then refreshes in the background).
    fn prefetch_tray_menus(&mut self) {
        let targets: Vec<(String, String)> = self
            .tray_items
            .iter()
            .filter_map(|item| {
                item.menu_path
                    .as_ref()
                    .map(|mp| (item.bus_name.clone(), mp.clone()))
            })
            .filter(|key| {
                !self.tray_menu_cache.contains_key(key)
                    && !self.tray_prefetch_inflight.iter().any(|(k, _)| k == key)
            })
            .collect();
        for (bus, menu_path) in targets {
            if let Some(handle) = &self.tray_handle {
                let (tx, rx) = std::sync::mpsc::channel();
                handle.fetch_menu(&bus, &menu_path, tx);
                self.tray_prefetch_inflight.push(((bus, menu_path), rx));
            }
        }
    }
}
