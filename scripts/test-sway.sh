#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: bash scripts/test-sway.sh path/to/VddSwitch" >&2
    exit 2
fi
binary=$(realpath "$1")
dir=$(mktemp -d)
agent=
compositor=
cleanup() {
    local status=$?
    if [[ $status != 0 ]]; then
        cat "$dir/sway.log" >&2 || true
        cat "$dir/agent.log" >&2 || true
    fi
    if [[ -n $agent ]]; then kill "$agent" 2>/dev/null || true; wait "$agent" 2>/dev/null || true; fi
    if [[ -n $compositor ]]; then kill "$compositor" 2>/dev/null || true; wait "$compositor" 2>/dev/null || true; fi
    rm -rf -- "$dir"
}
trap cleanup EXIT

export XDG_RUNTIME_DIR="$dir/runtime"
export XDG_CONFIG_HOME="$dir/config"
mkdir -m 700 "$XDG_RUNTIME_DIR"
printf '%s\n' 'xwayland disable' > "$dir/sway.conf"
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=0 \
    sway --config "$dir/sway.conf" > "$dir/sway.log" 2>&1 &
compositor=$!
export SWAYSOCK="$XDG_RUNTIME_DIR/sway-ipc.$(id -u).$compositor.sock"
for _ in {1..100}; do
    if [[ -S $SWAYSOCK ]]; then break; fi
    sleep 0.05
done
"$binary" status
fallback=$("$binary" provision)
physical=$("$binary" provision)
remote=$("$binary" provision)
swaymsg -- "output $remote disable"
settings=$("$binary" init-config)
jq --arg fallback "$fallback" --arg remote "$remote" \
    '.mode="auto" | .sway_output=$fallback | .remote_outputs=[$remote]
     | .poll_seconds=2 | .enable_seconds=0 | .disable_seconds=2' "$settings" > "$dir/settings.json"
"$binary" run "$dir/settings.json" > "$dir/agent.log" 2>&1 &
agent=$!

expect_output() {
    local active=$1
    for _ in {1..50}; do
        if "$binary" status "$dir/settings.json" |
            jq -e --argjson active "$active" 'any(.[]; .fallback and .active == $active)' >/dev/null; then
            return
        fi
        sleep 0.2
    done
    echo "Expected fallback active=$active" >&2
    "$binary" status "$dir/settings.json" >&2
    return 1
}

expect_output false
swaymsg -- "output $physical disable"
expect_output true
swaymsg -- "output $remote enable"
expect_output false
swaymsg -- "output $remote disable"
expect_output true
swaymsg -- "output $physical enable"
expect_output false
