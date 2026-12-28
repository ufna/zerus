#!/bin/sh
set -eu
if [ "$#" -ne 1 ]; then
    echo "Usage: sh $0 OUTPUT.wasm" >&2
    exit 2
fi
exec clang --target=wasm32 -std=c11 -Oz -Wall -Wextra -Werror \
    -ffreestanding -nostdlib -mno-bulk-memory \
    -Wl,--no-entry -Wl,--strip-all -Wl,--export-memory -Wl,--export=zerus_step_v1 \
    -Wl,--initial-memory=131072 -Wl,--max-memory=131072 \
    "$(dirname "$0")/starter.c" -o "$1"
