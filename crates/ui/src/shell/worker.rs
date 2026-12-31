//! Worker threads: every system call (status poll, exec action)
//! runs off the UI thread on a short-lived `std::thread`, reporting
//! owned plain data back over `mpsc`. Single-flight per source/area
//! is enforced by `ShellApp` (the QML panels each had one `Process`
//! and silently dropped actions while it ran).

use std::sync::Arc;
use std::sync::mpsc::Sender;

use serde_json::Value;
use zerodyne_core::Core;
use zerodyne_core::interaction::ResultData;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKey {
    Audio,
    Network,
    WifiScan,
    Performance,
    AgentUsage,
    Gpu,
}

impl SourceKey {
    pub fn target(self) -> &'static str {
        match self {
            SourceKey::Audio => "audio",
            SourceKey::Network => "network",
            SourceKey::WifiScan => "wifi",
            SourceKey::Performance => "performance",
            SourceKey::AgentUsage => "agent-usage",
            SourceKey::Gpu => "gpu",
        }
    }
}

/// One-flight-at-a-time areas, mirroring each QML panel's single
/// exec `Process`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecArea {
    AudioBar,
    AudioPanel,
    NetworkPanel,
    BluetoothPanel,
    PowerPanel,
}

/// What an exec completion means to the app (routing on the UI thread).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecTag {
    AudioBarAfterPoll,
    AudioPanel,
    NetworkConnect { ssid: String },
    NetworkDisconnect,
    NetworkForget { ssid: String },
    NetworkBandGet,
    NetworkBandSet { value: String },
    NetworkRescan,
    WifiQr,
    BluetoothPower,
    BluetoothDevice { action: String, address: String },
    Power { action: String },
}

impl ExecTag {
    pub fn area(&self) -> ExecArea {
        match self {
            ExecTag::AudioBarAfterPoll => ExecArea::AudioBar,
            ExecTag::AudioPanel => ExecArea::AudioPanel,
            ExecTag::NetworkConnect { .. }
            | ExecTag::NetworkDisconnect
            | ExecTag::NetworkForget { .. }
            | ExecTag::NetworkBandGet
            | ExecTag::NetworkBandSet { .. }
            | ExecTag::NetworkRescan
            | ExecTag::WifiQr => ExecArea::NetworkPanel,
            ExecTag::BluetoothPower | ExecTag::BluetoothDevice { .. } => ExecArea::BluetoothPanel,
            ExecTag::Power { .. } => ExecArea::PowerPanel,
        }
    }
}

#[derive(Debug)]
pub enum WorkerEvent {
    Status {
        source: SourceKey,
        result: Result<Value, String>,
    },
    Exec {
        tag: ExecTag,
        result: Result<ResultData, String>,
    },
    /// PAM authentication finished (session lock).
    PamDone {
        epoch: u64,
        result: Result<(), String>,
    },
}

/// Spawn a one-shot status poll.
pub fn spawn_status(core: Arc<Core>, tx: Sender<WorkerEvent>, source: SourceKey) {
    std::thread::spawn(move || {
        let result = core.status(source.target());
        let _ = tx.send(WorkerEvent::Status { source, result });
    });
}

/// Spawn a one-shot exec op with its routing tag.
pub fn spawn_exec(
    core: Arc<Core>,
    tx: Sender<WorkerEvent>,
    tag: ExecTag,
    op: String,
    args: Vec<String>,
) {
    std::thread::spawn(move || {
        let result = core.exec(&op, &args);
        let _ = tx.send(WorkerEvent::Exec { tag, result });
    });
}

/// Spawn a PAM authentication attempt (password never leaves this
/// thread's stack into logs/argv; see `zerodyne_core::pam`).
pub fn spawn_pam(epoch: u64, tx: Sender<WorkerEvent>, user: String, password: String) {
    std::thread::spawn(move || {
        let result = zerodyne_core::pam::authenticate(&user, &password);
        let _ = tx.send(WorkerEvent::PamDone { epoch, result });
    });
}
