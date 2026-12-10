#!/usr/bin/env bash
# Standalone CI scheduling of zerus-git's release check() commands.
set -euo pipefail
if [ "$#" -ne 1 ]; then
    echo 'Usage: arch-recipe-tests.sh {root-compile|root-test|gui-connector}' >&2
    exit 2
fi
cd "$(dirname "$0")/../.."
export RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR="$PWD/target"
export PATH="/usr/lib/ccache/bin:$PATH"

case "$1" in
    root-compile)
        echo '==> Starting prepare()...'
        cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
        echo '==> Starting check()...'
        cargo test --frozen --release --no-run -j 2
        ;;
    root-test)
        echo '==> Starting check()...'
        cargo test --frozen --release
        ;;
    gui-connector)
        echo '==> Starting prepare()...'
        host=$(rustc -vV | sed -n 's/^host: //p')
        cargo fetch --locked --target "$host"
        cargo fetch --locked --target "$host" --manifest-path services/mobile/connector/Cargo.toml
        cargo fetch --locked --target "$host" --manifest-path client/src-tauri/Cargo.toml
        (cd client && npm ci --no-audit --no-fund)
        echo '==> Starting build()...'
        # Tauri's library tests embed the frontend and exercise the source-built CLI.
        cargo build --frozen --release
        (cd client && npm run build)
        echo '==> Starting check()...'
        HGS_TEST_BIN="$CARGO_TARGET_DIR/release/hgs" \
        cargo test --frozen --release --manifest-path client/src-tauri/Cargo.toml --features video --lib
        cargo test --frozen --release --manifest-path services/mobile/connector/Cargo.toml \
            --lib --test config_vectors --test journal_vectors --test runtime_vectors --test mutations \
            --test launch_runtime --test binary
        ;;
    *)
        echo 'Usage: arch-recipe-tests.sh {root-compile|root-test|gui-connector}' >&2
        exit 2
        ;;
esac
