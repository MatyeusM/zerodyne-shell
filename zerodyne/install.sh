#!/usr/bin/env bash
# Build the optimized release binary and install it locally.
#
#   ./install.sh              -> ~/.local/bin/zerodyne
#   PREFIX=/usr/local ./install.sh
#
# The release profile in Cargo.toml is size-optimized
# (opt-level=z, lto, codegen-units=1, panic=abort, strip).
# A running instance keeps its current binary; restart it
# with `zerodyne -Q` followed by `zerodyne` to pick up the
# newly installed build.
set -euo pipefail

cd "$(dirname "$0")"

PREFIX="${PREFIX:-$HOME/.local}"
DEST="$PREFIX/bin/zerodyne"

echo "==> cargo build --release"
cargo build --release

echo "==> installing to $DEST"
install -D -m 0755 target/release/zerodyne "$DEST"

echo "==> verifying"
"$DEST" --help >/dev/null
ls -la "$DEST"
echo "installed: $DEST"
