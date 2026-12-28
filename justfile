# Match the other egui workspaces.
check:
    cargo fmt --all -- --check
    just file-lines
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

file-lines:
    python3 scripts/check-file-lines.py
