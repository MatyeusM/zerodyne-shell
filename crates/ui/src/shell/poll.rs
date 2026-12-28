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
}
mod results;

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

mod tray;
