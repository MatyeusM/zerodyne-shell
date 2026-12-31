//! The `Core` facade: owns the monitor/interaction registries and
//! exposes the old daemon's `status`/`exec` dispatch as plain
//! function calls. The shell calls these from worker threads.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use crate::interaction::{Registry as Interactions, ResultData};
use crate::monitor::Registry as Monitors;
use crate::runner::Ctx;

/// Per-request ceiling, as in the old daemon.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Core {
    monitors: Arc<Monitors>,
    interactions: Arc<Interactions>,
}

impl Core {
    /// Build a core with the default monitor/interaction wiring
    /// (identical registration to the old `Daemon::new`).
    pub fn new() -> Self {
        let core = Self {
            monitors: Arc::new(Monitors::new()),
            interactions: Arc::new(Interactions::new()),
        };

        use crate::monitor::audio::Monitor as AudioMon;
        use crate::monitor::gpu::Monitor as GpuMon;
        use crate::monitor::network::{Monitor as NetMon, ScanMonitor};
        use crate::monitor::performance::Monitor as PerfMon;
        use crate::monitor::powerprofile::Monitor as PpMon;
        use crate::monitor::system::Monitor as SysMon;
        core.monitors
            .must_register(Arc::new(crate::monitor::agents::Monitor::default()));
        core.monitors.must_register(Arc::new(NetMon::new()));
        core.monitors.must_register(Arc::new(ScanMonitor::new()));
        core.monitors.must_register(Arc::new(AudioMon::new()));
        core.monitors.must_register(Arc::new(GpuMon::new()));
        core.monitors.must_register(Arc::new(PpMon::new()));
        core.monitors.must_register(Arc::new(PerfMon::new()));
        core.monitors.must_register(Arc::new(SysMon::new()));

        use crate::interaction::audio::{
            InputDefaultHandler, InputMuteHandler, OutputDefaultHandler, OutputSwitchHandler,
            VolumeHandler,
        };
        use crate::interaction::bluetooth::{DeviceHandler, PowerHandler as BtPowerHandler};
        use crate::interaction::network::{
            ConnectHandler, DisconnectHandler, ForgetHandler, Handler as WifiBandHandler,
            QrHandler, ScanHandler,
        };
        use crate::interaction::power::Handler as PowerHandler;
        use crate::interaction::powerprofile::SetHandler;
        use crate::interaction::wallpaper::Handler as WallpaperHandler;
        core.interactions
            .must_register(Arc::new(WifiBandHandler::new()));
        core.interactions
            .must_register(Arc::new(ScanHandler::new()));
        core.interactions
            .must_register(Arc::new(ConnectHandler::new()));
        core.interactions
            .must_register(Arc::new(DisconnectHandler::new()));
        core.interactions
            .must_register(Arc::new(ForgetHandler::new()));
        core.interactions.must_register(Arc::new(QrHandler::new()));
        core.interactions
            .must_register(Arc::new(BtPowerHandler::new()));
        core.interactions
            .must_register(Arc::new(DeviceHandler::new()));
        core.interactions
            .must_register(Arc::new(VolumeHandler::new()));
        core.interactions
            .must_register(Arc::new(InputMuteHandler::new()));
        core.interactions
            .must_register(Arc::new(OutputDefaultHandler::new()));
        core.interactions
            .must_register(Arc::new(InputDefaultHandler::new()));
        core.interactions
            .must_register(Arc::new(OutputSwitchHandler::new()));
        core.interactions
            .must_register(Arc::new(PowerHandler::new()));
        core.interactions.must_register(Arc::new(SetHandler::new()));
        core.interactions
            .must_register(Arc::new(WallpaperHandler::new()));
        core
    }

    pub fn monitor_names(&self) -> Vec<String> {
        self.monitors.names()
    }

    pub fn operation_names(&self) -> Vec<String> {
        self.interactions.names()
    }

    /// Monitor snapshot by target name, under a caller-supplied ctx.
    pub fn status_with_ctx(&self, ctx: &Ctx, target: &str) -> Result<Value> {
        self.monitors.snapshot(ctx, target)
    }

    /// Monitor snapshot by target name (30s request ceiling).
    pub fn status(&self, target: &str) -> Result<Value, String> {
        self.status_with_ctx(&Ctx::new().with_timeout(REQUEST_TIMEOUT), target)
            .map_err(|e| e.to_string())
    }

    /// Interaction by op name, under a caller-supplied ctx.
    pub fn exec_with_ctx(&self, ctx: &Ctx, op: &str, args: &[String]) -> Result<ResultData> {
        self.interactions.exec(ctx, op, args)
    }

    /// Interaction by op name (30s request ceiling).
    pub fn exec(&self, op: &str, args: &[String]) -> Result<ResultData, String> {
        self.exec_with_ctx(&Ctx::new().with_timeout(REQUEST_TIMEOUT), op, args)
            .map_err(|e| e.to_string())
    }

    /// Start background collection (currently all no-ops except the
    /// wifi scan monitor's lazy kick, kept for parity).
    pub fn start_background(&self) {
        self.monitors.start_all(&Ctx::new());
    }

    /// Stop background collection; cancels an in-flight wifi scan.
    pub fn stop_background(&self) {
        self.monitors.stop_all();
    }
}

impl Default for Core {
    fn default() -> Self {
        Self::new()
    }
}
