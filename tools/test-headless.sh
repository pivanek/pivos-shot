#!/usr/bin/env bash
# Runs the unit tests and pivos-shot itself in a headless labwc of its own with two
# outputs, so the desktop and the user's files are not touched (temporary HOME).
# Checks: the tests that need a display, "full" saves one image of both outputs, "region"
# opens one overlay per output (screenshot of it: out/test-headless/overlay.png).
# Usage: tools/test-headless.sh   (builds the release binary first)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/out/test-headless
command -v labwc >/dev/null || { echo "ERROR: labwc is missing" >&2; exit 2; }
command -v grim >/dev/null || { echo "ERROR: grim is missing" >&2; exit 2; }
cargo build --release --locked --manifest-path "$ROOT/Cargo.toml"
BIN=$ROOT/target/release/pivos-shot

# short path: Wayland socket paths are limited to 108 bytes
T=$(mktemp -d /tmp/pshot.XXXX)
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$T"; }
trap cleanup EXIT
mkdir -p "$T/rt" "$T/home" "$T/cfg" "$OUT"
chmod 700 "$T/rt"
(
  export XDG_RUNTIME_DIR=$T/rt XDG_CONFIG_HOME=$T/cfg
  unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS LABWC_PID
  exec env WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=2 WLR_RENDERER=pixman \
    WLR_LIBINPUT_NO_DEVICES=1 labwc >"$T/labwc.log" 2>&1
) &
pids+=($!)
sock=
for _ in $(seq 50); do
  sock=$(ls "$T/rt" 2>/dev/null | grep -m1 -E '^wayland-[0-9]+$' || true)
  [[ -n $sock ]] && break
  sleep 0.1
done
[[ -n $sock ]] || { echo "ERROR: labwc did not start" >&2; cat "$T/labwc.log" >&2; exit 2; }
# cargo and rustup keep their own directories when HOME changes
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
export XDG_RUNTIME_DIR=$T/rt XDG_CONFIG_HOME=$T/cfg HOME=$T/home WAYLAND_DISPLAY=$sock
export GDK_DEBUG=no-portals GIO_USE_VFS=local
unset DISPLAY DBUS_SESSION_BUS_ADDRESS

fail=0
ok() { echo "OK      $*"; }
bad() { echo "FAILED  $*"; fail=1; }

if cargo test --release --locked --manifest-path "$ROOT/Cargo.toml" -q -- --nocapture >"$T/test.log" 2>&1 \
    && ! grep -q "crop test skipped" "$T/test.log"; then
  ok "unit tests with a display"
else
  bad "unit tests with a display"; cat "$T/test.log"
fi

if path=$("$BIN" full --no-copy) && [[ $(file -b "$path") == "PNG image data, 2560 x 720,"* ]]; then
  ok "full: $path"
else
  bad "full: ${path:-no file}"
fi

dbus-run-session -- sh -c 'echo $$ >"$0/pid"; exec "$@"' "$T" "$BIN" region >"$T/region.log" 2>&1 &
pids+=($!)
sleep 3
pid=$(cat "$T/pid" 2>/dev/null || true)
if [[ -n $pid && -e /proc/$pid ]]; then
  rss=$(awk '$1 == "Rss:" { printf "%.0f", $2 / 1024 }' "/proc/$pid/smaps_rollup")
  grim "$OUT/overlay.png"
  ok "region: overlay is up (RSS $rss MB), screenshot $OUT/overlay.png"
  kill "$pid"
else
  bad "region: not running"; cat "$T/region.log"
fi
exit $fail
