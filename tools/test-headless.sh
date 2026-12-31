#!/usr/bin/env bash
# Runs the unit tests and pivos-shot itself in a headless labwc of its own with two
# outputs, so the desktop and the user's files are not touched (temporary HOME).
# Checks: the tests that need a display; "full" saves one image of both outputs, named
# Screenshot_<date>_<time>.png in ~/Pictures/Screenshots or the XDG pictures directory;
# "full --no-copy" leaves the clipboard alone, "full" puts the PNG on it; "--delay" waits;
# "region" opens one overlay per output (screenshot of it: out/test-headless/overlay.png),
# its hint has the built-in panel colour, or pv_panel from a PivOS palette file
# ($XDG_CONFIG_HOME/pivos/theme/gtk.css), and Esc cancels it (needs wtype, otherwise SKIP).
# Every check prints PASS, FAIL or SKIP; the exit code is 1 when one failed.
# Needs labwc, grim, wl-clipboard, file, dbus-run-session; wtype is optional.
# Usage: tools/test-headless.sh   (builds the release binary first)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/out/test-headless
command -v labwc >/dev/null || { echo "ERROR: labwc is missing" >&2; exit 2; }
for tool in grim wl-paste wl-copy file dbus-run-session; do
  command -v $tool >/dev/null || { echo "ERROR: $tool is missing" >&2; exit 2; }
done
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
pass() { echo "PASS  $*"; }
bad() { echo "FAIL  $*"; fail=1; }
skip() { echo "SKIP  $*"; }
# Screenshot_2026-12-31_14-05-09.png (or _2, _3, ... in the same second)
name_re='^Screenshot_[0-9]{4}-[0-9]{2}-[0-9]{2}_[0-9]{2}-[0-9]{2}-[0-9]{2}(_[0-9]+)?\.png$'
size='2560 x 720'   # two 1280x720 headless outputs side by side
png_of_size() { [[ $(file -b "$1") == "PNG image data, $size,"* ]]; }

if cargo test --release --locked --manifest-path "$ROOT/Cargo.toml" -q -- --nocapture >"$T/test.log" 2>&1 \
    && ! grep -q "crop test skipped" "$T/test.log"; then
  pass "unit tests with a display"
else
  bad "unit tests with a display"; cat "$T/test.log"
fi

# nothing has been copied in this session yet, so the clipboard must still be empty after it
path=$("$BIN" full --no-copy) || true
if [[ -n $path && -f $path ]] && png_of_size "$path"; then
  pass "full --no-copy: saved $path"
else
  bad "full --no-copy: ${path:-no file}"
fi
if [[ $path == "$HOME/Pictures/Screenshots/"* && $(basename "$path") =~ $name_re ]]; then
  pass "full: saved to ~/Pictures/Screenshots as Screenshot_<date>_<time>.png"
else
  bad "full: unexpected path ${path:-none}"
fi
if types=$(wl-paste --list-types 2>/dev/null) && [[ -n $types ]]; then
  bad "full --no-copy: the clipboard has $types"
else
  pass "full --no-copy: clipboard untouched"
fi

path=$("$BIN" full) || true
if [[ -n $path && -f $path ]] && png_of_size "$path"; then
  pass "full: saved $path"
else
  bad "full: ${path:-no file}"
fi
if timeout 5 wl-paste --no-newline --type image/png >"$T/clip.png" 2>/dev/null \
    && png_of_size "$T/clip.png"; then
  pass "full: clipboard has an image/png of $size"
else
  bad "full: clipboard: $(file -b "$T/clip.png" 2>/dev/null)"
fi

start=$(date +%s.%N)
path=$("$BIN" full --no-copy --delay 1) || true
if [[ -n $path && -f $path ]]; then
  late=$(awk -v m="$(date -r "$path" +%s.%N)" -v s="$start" 'BEGIN { printf "%.2f", m - s }')
  if awk -v d="$late" 'BEGIN { exit !(d >= 1) }'; then
    pass "--delay 1: file written ${late} s after the start"
  else
    bad "--delay 1: file written only ${late} s after the start"
  fi
else
  bad "--delay 1: no file"
fi

mkdir -p "$XDG_CONFIG_HOME"
printf 'XDG_PICTURES_DIR="$HOME/Bilder"\n' >"$XDG_CONFIG_HOME/user-dirs.dirs"
path=$("$BIN" full --no-copy) || true
if [[ $path == "$HOME/Bilder/Screenshots/"* && $(basename "$path") =~ $name_re && -f $path ]]; then
  pass "full: saved to the XDG pictures directory: $path"
else
  bad "full: user-dirs.dirs ignored: ${path:-no file}"
fi
rm "$XDG_CONFIG_HOME/user-dirs.dirs"

# region: starts in its own D-Bus session (GApplication), writes its pid to $T/pid
start_region() {
  rm -f "$T/pid"
  dbus-run-session -- sh -c 'echo $$ >"$0/pid"; exec "$@"' "$T" "$BIN" region >"$T/region.log" 2>&1 &
  pids+=($!)
  region_job=$!
  sleep 3
  pid=$(cat "$T/pid" 2>/dev/null || true)
  [[ -n $pid && -e /proc/$pid ]]
}

# "r g b" of one screen pixel (logical = physical here, scale 1)
pixel() { grim -t ppm -g "$1,$2 1x1" - | tail -c 3 | od -An -tu1 | xargs; }
# the hint's background on both outputs (2 px below its top edge, at its centre, above the
# text) is within 12 of r g b in every channel (anti-aliasing, the 8 % that shows through)
hint_is() {
  local want=($1 $2 $3) x got
  for x in 640 1920; do
    got=($(pixel $x 34))
    for c in 0 1 2; do
      (( ${got[c]:-999} - ${want[c]} <= 12 && ${want[c]} - ${got[c]:-999} <= 12 )) \
        || { echo "${got[*]} at $x,34"; return 1; }
    done
  done
}

if start_region; then
  rss=$(awk '$1 == "Rss:" { printf "%.0f", $2 / 1024 }' "/proc/$pid/smaps_rollup")
  grim "$OUT/overlay.png"
  pass "region: overlay is up (RSS $rss MB), screenshot $OUT/overlay.png"
  # no palette file: rgba(24, 24, 24, 0.92) over the dimmed black screen
  if got=$(hint_is 22 22 22); then
    pass "region: no palette file, the hint keeps the built-in colour"
  else
    bad "region: no palette file, hint colour $got, expected about 22 22 22"
  fi
  kill "$pid"
  wait "$region_job" 2>/dev/null || true
else
  bad "region: not running"; cat "$T/region.log"
fi

mkdir -p "$XDG_CONFIG_HOME/pivos/theme"
printf '/* test palette */\n@define-color pv_panel #00C853;\n@define-color pv_text #000000;\n' \
  >"$XDG_CONFIG_HOME/pivos/theme/gtk.css"
if start_region; then
  rss=$(awk '$1 == "Rss:" { printf "%.0f", $2 / 1024 }' "/proc/$pid/smaps_rollup")
  grim "$OUT/overlay-palette.png"
  # #00C853 at 92 % over black
  if got=$(hint_is 0 184 76); then
    pass "region: the hint has pv_panel from the palette (RSS $rss MB), $OUT/overlay-palette.png"
  else
    bad "region: palette ignored, hint colour $got, expected about 0 184 76"
  fi
  kill "$pid"
  wait "$region_job" 2>/dev/null || true
else
  bad "region with a palette: not running"; cat "$T/region.log"
fi
rm -r "$XDG_CONFIG_HOME/pivos"

if ! command -v wtype >/dev/null; then
  skip "region: Esc cancels (wtype is missing, no way to send a key to labwc)"
elif start_region; then
  before=$(find "$HOME" -name '*.png' | wc -l)
  wtype -k Escape
  code=0
  timeout 5 tail --pid="$pid" -f /dev/null || code=timeout
  wait "$region_job" || code=$?
  after=$(find "$HOME" -name '*.png' | wc -l)
  if [[ $code == 1 && $after == "$before" ]]; then
    pass "region: Esc cancels (exit code 1, nothing saved)"
  else
    bad "region: Esc: exit code $code, PNG files $before -> $after"; cat "$T/region.log"
    kill "$pid" 2>/dev/null || true
  fi
else
  bad "region: not running"; cat "$T/region.log"
fi
exit $fail
