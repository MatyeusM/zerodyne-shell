//! zerodyne-core — system observation and control for the zerodyne
//! shell, ported from the zerodyne daemon (same monitors, interactions,
//! parsers and wire shapes where a CLI still prints JSON).
//!
//! Layer layout (mirrors the original daemon, minus its lazy lifecycle —
//! the shell process is long-lived and hosts this core directly):
//!
//! * `runner` — the single boundary for spawning system commands,
//!   with `Ctx` deadlines/cancellation.
//! * `caps` — cached PATH capability probe.
//! * `paths` — runtime socket/pid locations (`zerodyne`).
//! * `ipc` — newline-delimited JSON request/response helpers, kept so
//!   the shell's control socket speaks the old envelope.
//! * `monitor` — read-only observation (`status <target>`).
//! * `interaction` — state-changing operations (`exec <op>`).
//! * `hyprland` — Hyprland socket client + event stream.
//! * `desktop` — `.desktop` entry discovery/parsing/launching.
//! * `pam` — in-process PAM authentication for the session lock.
//! * `service` — the `Core` facade wiring registries together; this is
//!   what the shell binary and the one-shot CLI both call.

pub mod bluez;
pub mod caps;
pub mod clock;
pub mod desktop;
pub mod hyprland;
pub mod interaction;
pub mod ipc;
pub mod monitor;
pub mod notifications;
pub mod pam;
pub mod paths;
pub mod runner;
pub mod service;
pub mod tray;

pub use service::Core;

/// Go's `fmt.Sprintf("%s", []string{...})` renders as `[a b c]`. A few
/// error messages are matched verbatim by callers, so keep that shape.
pub(crate) fn go_list(items: &[String]) -> String {
    format!("[{}]", items.join(" "))
}
