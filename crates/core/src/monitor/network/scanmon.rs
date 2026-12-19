//! The "wifi" monitor: an instant cache of visible APs, refreshed on
//! demand. A `status wifi` snapshot never scans synchronously: when the
//! cache is stale it kicks a single background refresh and serves the
//! current cache (stale-while-revalidate), so scans happen only in
//! response to snapshot requests — in practice the network panel polling
//! while it is open. There is no daemon-lifetime rescan loop: with the
//! panel closed, nobody asks and the radio is never scanned.

use anyhow::Result;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::scan::{ScanNetwork, scan_device, scan_visible};
use crate::monitor::Monitor as MonitorTrait;
use crate::runner::{CancelToken, Ctx, OutputRunner, Runner};

/// How long a successful scan stays fresh. A snapshot older than this
/// kicks one background refresh; the panel polls every 15 s while open,
/// so full rescans land roughly every 30–45 s of panel-open time.
pub const SCAN_INTERVAL: Duration = Duration::from_secs(10); // was 30s in the daemon; panels poll at 15s, so 10s keeps the cache honest

#[derive(Default)]
struct ScanCache {
    dev: String,
    nets: Vec<ScanNetwork>,
    refreshed_at: Option<Instant>,
    refreshing: bool,
}

/// The registered "wifi" monitor.
pub struct ScanMonitor {
    run: Arc<dyn Runner>,
    state: Arc<Mutex<ScanCache>>,
    cancel: Mutex<Option<CancelToken>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for ScanMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanMonitor {
    pub fn new() -> Self {
        // Real NM scans take several seconds; the short default would kill
        // every background refresh.
        Self::with_runner(Arc::new(OutputRunner {
            timeout: Duration::from_secs(25),
        }))
    }

    pub fn new_with_runner(run: Arc<dyn Runner>) -> Self {
        Self::with_runner(run)
    }

    fn with_runner(run: Arc<dyn Runner>) -> Self {
        Self {
            run,
            state: Arc::new(Mutex::new(ScanCache::default())),
            cancel: Mutex::new(None),
            worker: Mutex::new(None),
        }
    }

    /// One real scan into the cache, synchronously. Slow path only.
    pub fn refresh(&self, ctx: &Ctx) {
        lock(&self.state).refreshing = true;
        refresh_into(&self.run, &self.state, ctx);
    }

    /// Spawn the single-flight background refresh if the cache is stale.
    /// The caller (snapshot) has already set `refreshing` under the lock.
    fn kick_refresh(&self) {
        let token = CancelToken::new();
        let run = self.run.clone();
        let state = self.state.clone();
        // Fresh context (no caller deadline): the refresh outlives the
        // kicking request; only stop() cancels it.
        let worker_ctx = Ctx::new().with_cancel(token.clone());
        let handle = thread::spawn(move || refresh_into(&run, &state, &worker_ctx));
        *lock(&self.cancel) = Some(token);
        *lock(&self.worker) = Some(handle);
    }
}

fn lock<T>(mu: &Mutex<T>) -> MutexGuard<'_, T> {
    mu.lock().unwrap_or_else(|e| e.into_inner())
}

fn scan_once(run: &Arc<dyn Runner>, ctx: &Ctx) -> Option<(String, Vec<ScanNetwork>)> {
    let dev = scan_device(ctx, run.as_ref());
    if dev.is_empty() {
        return None;
    }
    let nets = scan_visible(ctx, run.as_ref(), &dev, true).ok()?;
    Some((dev, nets))
}

fn refresh_into(run: &Arc<dyn Runner>, state: &Arc<Mutex<ScanCache>>, ctx: &Ctx) {
    let outcome = scan_once(run, ctx);
    let mut s = lock(state);
    if let Some((dev, nets)) = outcome {
        s.dev = dev;
        s.nets = nets;
        s.refreshed_at = Some(Instant::now());
    }
    s.refreshing = false;
}

impl MonitorTrait for ScanMonitor {
    fn name(&self) -> &'static str {
        "wifi"
    }

    /// Instant: serves the cache, never scans. A stale cache kicks one
    /// background refresh (single-flight) for the next snapshot.
    fn snapshot(&self, _ctx: &Ctx) -> Result<Value> {
        let (value, kick) = {
            let mut s = lock(&self.state);
            let stale = s.refreshed_at.is_none_or(|t| t.elapsed() >= SCAN_INTERVAL);
            let kick = stale && !s.refreshing;
            if kick {
                s.refreshing = true;
            }
            (json!({ "device": s.dev, "networks": s.nets }), kick)
        };
        if kick {
            self.kick_refresh();
        }
        Ok(value)
    }

    /// No background collection: refreshes are snapshot-driven (see the
    /// module doc), so there is nothing to warm at daemon start.
    fn start(&self, _ctx: &Ctx) -> Result<()> {
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        // Cancel first, then join: an in-flight nmcli is killed rather than
        // holding shutdown for the full 25s scan timeout.
        if let Some(token) = lock(&self.cancel).take() {
            token.cancel();
        }
        if let Some(handle) = lock(&self.worker).take() {
            let _ = handle.join();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FnRunner;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    #[test]
    fn stop_cancels_in_flight_scan() {
        let entered = Arc::new(AtomicBool::new(false));
        let seen = entered.clone();
        let run = Arc::new(FnRunner(move |ctx, name, _args| {
            if name == "nmcli" {
                seen.store(true, Ordering::SeqCst);
                // Stands in for a child nmcli that run_process would kill.
                while !ctx.is_cancelled() {
                    thread::sleep(Duration::from_millis(2));
                }
                return Err("cancelled".into());
            }
            Ok(String::new())
        }));
        let monitor = ScanMonitor::new_with_runner(run);
        // A snapshot kicks the background refresh; stop cancels it.
        let _ = monitor.snapshot(&Ctx::new()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !entered.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "worker never started");
            thread::sleep(Duration::from_millis(1));
        }
        let started = Instant::now();
        monitor.stop().unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "stop took {:?}",
            started.elapsed()
        );
    }

    /// Stub runner answering one scan cycle, counting forced rescans.
    fn counting_scan(rescans: Arc<Mutex<usize>>) -> impl Runner {
        FnRunner(move |_ctx, name, args| {
            let key = format!("{} {}", name, args.join(" "));
            if key.contains("dev wifi list") && key.contains("--rescan yes") {
                *rescans.lock().unwrap() += 1;
            }
            if key.starts_with("nmcli -e no -t -f DEVICE,TYPE,STATE device status") {
                Ok("wlan0:wifi:connected\n".to_string())
            } else if key.starts_with("nmcli -e no -t -f IN-USE") {
                Ok("*:80:WPA2:AA:BB:CC:DD:EE:FF:Home\n".to_string())
            } else if key.starts_with("nmcli -e no -t -f NAME connection show") {
                Ok("Home\n".to_string())
            } else {
                Ok(String::new())
            }
        })
    }

    fn await_networks(monitor: &ScanMonitor) -> Value {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let v = monitor.snapshot(&Ctx::new()).unwrap();
            if v["networks"].as_array().is_some_and(|n| !n.is_empty()) {
                return v;
            }
            assert!(Instant::now() < deadline, "cache never refreshed");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn snapshot_kicks_single_flight_refresh() {
        let rescans = Arc::new(Mutex::new(0usize));
        let monitor = ScanMonitor::new_with_runner(Arc::new(counting_scan(rescans.clone())));

        // First snapshot serves the empty cache and kicks the refresh;
        // repeated snapshots while it runs (or while fresh) must not
        // start another scan.
        let first = monitor.snapshot(&Ctx::new()).unwrap();
        assert!(first["networks"].as_array().unwrap().is_empty());
        let v = await_networks(&monitor);
        assert_eq!(v["networks"][0]["ssid"], "Home");
        for _ in 0..3 {
            let _ = monitor.snapshot(&Ctx::new()).unwrap();
        }
        thread::sleep(Duration::from_millis(50));
        assert_eq!(*rescans.lock().unwrap(), 1, "exactly one forced rescan");
    }

    #[test]
    fn stale_cache_rescans_on_next_snapshot() {
        let rescans = Arc::new(Mutex::new(0usize));
        let monitor = ScanMonitor::new_with_runner(Arc::new(counting_scan(rescans.clone())));
        let _ = await_networks(&monitor);
        assert_eq!(*rescans.lock().unwrap(), 1);

        // Backdate the successful scan past the freshness window: the
        // next snapshot must kick exactly one more refresh.
        {
            let mut s = lock(&monitor.state);
            s.refreshed_at = Instant::now().checked_sub(SCAN_INTERVAL + Duration::from_secs(1));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while *rescans.lock().unwrap() < 2 {
            assert!(Instant::now() < deadline, "stale snapshot never rescanned");
            let _ = monitor.snapshot(&Ctx::new()).unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(50));
        assert_eq!(*rescans.lock().unwrap(), 2);
    }
}
