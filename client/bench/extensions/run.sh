#!/usr/bin/env bash
# Explicit Linux-only WebKitGTK run. Only the JSON report goes to stdout.
set -euo pipefail
options=()
timeout=300
if [[ ${1:-} == --mac || ${1:-} == --mac-smoke || ${1:-} == --mac-balanced ]]; then
    if (( $# > 1 )); then echo "Mac modes take no other arguments" >&2; exit 2; fi
    if [[ $1 != --mac-smoke ]]; then
        options=(--extensions-mac 20)
        if [[ $1 == --mac-balanced ]]; then options+=(--balanced-input); fi
        set -- 3
        timeout=720
    else
        set -- 1
        options=(--extensions-mac 4)
    fi
elif (( $# > 1 )) || [[ ! ${1:-3} =~ ^[1-5]$ ]]; then
    echo "usage: bash client/bench/extensions/run.sh [pairs: 1-5 | --mac | --mac-balanced | --mac-smoke]" >&2
    exit 2
fi
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch/home" XDG_RUNTIME_DIR="$scratch/runtime" XDG_CONFIG_HOME="$scratch/config" PYTHONDONTWRITEBYTECODE=1
export XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache" XDG_STATE_HOME="$scratch/state"
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
./node_modules/.bin/vite build bench/extensions --config vite.config.ts --outDir "$scratch/dist" --logLevel error >&2
ZERUS_BENCH_DISPLAY=xvfb bench/run-webkitgtk.sh --dist "$scratch/dist" --out "$scratch/report.json" \
    --timeout "$timeout" --runs "${1:-3}" --idle-seconds 1 --label extensions-xvfb "${options[@]}"
cat "$scratch/report.json"
