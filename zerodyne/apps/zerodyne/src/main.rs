//! zerodyne binary: thin entry point. CLI parsing lives in `cli`,
//! the running shell (Wayland backend, IPC host, D-Bus services)
//! arrives in `host`/`backend` modules.

mod backend;
mod cli;
mod client;
mod egl;
mod host;

fn main() {
    std::process::exit(cli::main());
}
