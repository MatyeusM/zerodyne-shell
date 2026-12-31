#!/usr/bin/env bash
# Refresh a live Wayland shell without tying its lifetime to this terminal.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${WAYLAND_DISPLAY:?Run from a Wayland session}"
runtime="${XDG_RUNTIME_DIR:?Missing user runtime directory}/zerodyne"
case "$*" in
    "") cargo build -p zerodyne
        binary="${CARGO_TARGET_DIR:-target}/debug/zerodyne" ;;
    --installed) binary="${PREFIX:-$HOME/.local}/bin/zerodyne" ;;
    *) echo "Usage: $0 [--installed]" >&2; exit 2 ;;
esac
binary=$(realpath -e "$binary")
"$binary" --help >/dev/null
unit="zerodyne-refresh-$$.service"
systemd-run --user --collect --unit="$unit" --setenv=WAYLAND_DISPLAY \
    --setenv=HYPRLAND_INSTANCE_SIGNATURE "$binary" -Rf
for ((i=0; i<100; i++)); do
    sleep 0.1
    pid=$(systemctl --user show "$unit" -p MainPID --value) || break
    [[ "$pid" =~ ^[1-9][0-9]*$ ]] || break
    if [[ -S "$runtime/zerodyne.sock" && -r "$runtime/zerodyne.pid" &&
          "$(<"$runtime/zerodyne.pid")" == "$pid" && "/proc/$pid/exe" -ef "$binary" ]]; then
        sleep 1
        if systemctl --user is-active --quiet "$unit"; then
            echo "Running $binary (PID $pid)"
            exit 0
        fi
    fi
done
journalctl --user -b -u "$unit" --no-pager -n 8 >&2
exit 1
