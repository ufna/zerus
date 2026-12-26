#!/usr/bin/env bash
# Developer rehearsal. Use the existing Cargo target and a disposable Python environment.
set -euo pipefail
umask 077
if [[ $# -gt 1 || ($# -eq 1 && $1 != compare && $1 != serve) ]]; then
    echo "usage: run.sh [compare|serve]" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
if [[ -n ${CARGO_TARGET_DIR:-} && $CARGO_TARGET_DIR != /* ]]; then
    export CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR"
fi
cd "$here"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/../target}"
cargo build --locked --manifest-path ../Cargo.toml --example catalog
if [[ ${1:-} == compare ]]; then
    cargo build --locked --manifest-path ../../extension-repository/Cargo.toml --example repository-review
fi
work=$(mktemp -d "${TMPDIR:-/tmp}/zerus-repository.XXXXXXXX")
server=
cleanup() {
    if [[ -n $server ]]; then
        kill -TERM "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
export TMPDIR="$work"
uv venv --quiet --no-python-downloads --python "${PYTHON:-python3}" "$work/venv"
uv pip sync --quiet --require-hashes --only-binary=:all: --python "$work/venv/bin/python" requirements.txt
python="$work/venv/bin/python"
if [[ ${1:-} == serve ]]; then
    trap 'exit 143' TERM
    trap 'exit 130' INT
    trap 'exit 129' HUP
    "$python" -B -W error serve.py <&0 &
    server=$!
    wait "$server"
    server=
else
    "$python" -B -W error -m unittest discover
    "$python" -B -W error rehearsal.py "$@"
fi
