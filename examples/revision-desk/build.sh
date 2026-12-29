#!/bin/sh
set -eu
if [ "$#" -eq 1 ]; then
    mode=0
elif [ "$#" -eq 2 ] && [ "$2" = "--reference" ]; then
    mode=1
else
    echo "Usage: sh $0 OUTPUT.wasm [--reference]" >&2
    exit 2
fi
exec clang --target=wasm32 -std=c11 -Oz -Wall -Wextra -Werror -DGIT_REFERENCE="$mode" \
    -ffreestanding -nostdlib -mno-bulk-memory \
    -Wl,--no-entry -Wl,--strip-all -Wl,--export-memory -Wl,--export=zerus_step_v1 \
    -Wl,--initial-memory=131072 -Wl,--max-memory=131072 \
    "$(dirname "$0")/desk.c" -o "$1"
