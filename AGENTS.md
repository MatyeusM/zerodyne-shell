# Zerodyne Shell — Rust and egui

The active workspace is `apps/` and `crates/`. Run `just check` for formatting,
file size, Clippy and tests. Each Rust file must stay within 300 lines of code,
excluding comments, blank lines and tests. Run `python3 scripts/check-file-lines.py`
and split overlong files into focused child modules, preserving public paths.

For a live local refresh, run `./scripts/refresh.sh` from the active
Wayland session. It builds the debug binary, uses the lock-aware restart
and verifies the new process and socket. It leaves the installed binary
alone. For an explicitly requested release install and refresh, run
`./install.sh && ./scripts/refresh.sh --installed`. Installation alone
updates the file on disk. Never bypass a refused restart while locked.
