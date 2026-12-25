#!/usr/bin/env bash
# Developer rehearsal. Use the existing Cargo target and a disposable Python environment.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
if [[ -n ${CARGO_TARGET_DIR:-} && $CARGO_TARGET_DIR != /* ]]; then
    export CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR"
fi
cd "$here"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/../target}"
cargo build --locked --manifest-path ../Cargo.toml --example catalog
work=$(mktemp -d "${TMPDIR:-/tmp}/zerus-repository.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export TMPDIR="$work"
uv venv --quiet --no-python-downloads --python "${PYTHON:-python3}" "$work/venv"
uv pip sync --quiet --require-hashes --only-binary=:all: --python "$work/venv/bin/python" requirements.txt
"$work/venv/bin/python" -B -W error -m unittest discover
"$work/venv/bin/python" -B -W error rehearsal.py
