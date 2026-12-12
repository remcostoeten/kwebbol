#!/usr/bin/env bash
# Usage: try-window.sh <binary> <steps.sh> <output folder>
set -euo pipefail

if [ "${1:-}" != "--inside" ]; then
    [ $# -eq 3 ] || { sed -n 2p "$0"; exit 2; }
    for tool in Xvfb xdotool import ffmpeg python3 dbus-run-session gnome-keyring-daemon unshare; do
        command -v "$tool" >/dev/null || { echo "missing: $tool"; exit 1; }
    done
    binary=$(realpath "$1")
    steps=$(realpath "$2")
    mkdir -p "$3"
    out=$(realpath "$3")
    repo=$(cd "$(dirname "$(realpath "$0")")/../../../.." && pwd)
    # The path stays short because Unix sockets allow about 100 characters.
    home=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/try.XXXX")
    trap 'rm -rf "$home"' EXIT
    # A network namespace of its own keeps the app offline.
    unshare --map-current-user --net --pid --fork --mount-proc --kill-child \
        dbus-run-session -- "$(realpath "$0")" --inside "$binary" "$steps" "$out" "$repo" "$home" 2>"$out/session.log" ||
        { tail -20 "$out/session.log"; exit 1; }
    exit 0
fi

shift
binary=$1 steps=$2 OUT=$3 repo=$4 home=$5
app=$(sed -n 's/^name = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
fonts="${XDG_DATA_HOME:-$HOME/.local/share}/fonts"

export HOME=$home XDG_DATA_HOME=$home/data XDG_CACHE_HOME=$home/cache XDG_CONFIG_HOME=$home/config XDG_RUNTIME_DIR=$home/run
unset WAYLAND_DISPLAY DISPLAY XDG_ACTIVATION_TOKEN
mkdir -p "$XDG_DATA_HOME/$app" "$XDG_CONFIG_HOME/$app" "$XDG_CACHE_HOME/$app"
mkdir -m 700 "$XDG_RUNTIME_DIR"
if [ -d "$fonts" ]; then ln -s "$fonts" "$XDG_DATA_HOME/fonts"; fi
python3 "$repo/.claude/skills/try-window/scripts/seed.py" "$repo/src/db.rs" "$XDG_DATA_HOME/$app/messages.db" "$XDG_CACHE_HOME/$app/media"
python3 - "$XDG_CONFIG_HOME/$app/settings.json" <<'P'
import json, os, sys
settings = {"theme": os.environ.get("THEME", "midnight"), **json.loads(os.environ.get("SETTINGS", "{}"))}
open(sys.argv[1], "w").write(json.dumps(settings))
P
echo | gnome-keyring-daemon --unlock --components=secrets >/dev/null

Xvfb -displayfd 3 -screen 0 1440x900x24 3>"$home/display" 2>/dev/null &
screen=$!
trap 'kill "${APP_PID:-}" "$screen" 2>/dev/null || true; wait "$screen" 2>/dev/null || true' EXIT
for _ in $(seq 50); do [ -s "$home/display" ] && break; sleep .1; done
DISPLAY=:$(cat "$home/display")
export DISPLAY

cpu() { awk '{print $1}' "/proc/$APP_PID/task/$APP_PID/schedstat"; }
shot() { import -window root "$OUT/$1.png"; }
measure() {
    local label=$1 count=$2 before after
    shift 2
    before=$(cpu)
    "$@"
    sleep .6
    after=$(cpu)
    awk -v l="$label" -v n="$count" -v t=$((after - before)) 'BEGIN { printf "%s: %.2f ms each\n", l, t / n / 1e6 }' | tee -a "$OUT/measure.txt"
}
memory() { awk -v l="$1" '/^Private_Dirty/ { printf "%s: %d MB private memory\n", l, $2 / 1024 }' "/proc/$APP_PID/smaps_rollup" | tee -a "$OUT/measure.txt"; }

: >"$OUT/measure.txt"
started=$(date +%s%N)
"$binary" >"$OUT/app.log" 2>&1 &
APP_PID=$!
xdotool search --sync --onlyvisible --pid "$APP_PID" >/dev/null 2>&1 &
finder=$!
for _ in $(seq 200); do kill -0 "$finder" 2>/dev/null || break; sleep .05; done
echo "$((($(date +%s%N) - started) / 1000000)) ms until the window exists" >"$OUT/start.txt"
sleep 3
kill -0 "$APP_PID" || { cat "$OUT/app.log" >&2; exit 1; }

set +e
# shellcheck disable=SC1090
source "$steps"
kill -0 "$APP_PID" 2>/dev/null || { echo "the app stopped during the steps" >&2; cat "$OUT/app.log" >&2; exit 1; }
