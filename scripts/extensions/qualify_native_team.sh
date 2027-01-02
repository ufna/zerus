#!/usr/bin/env bash
# Explicit Linux QA only. Supply standalone native executables, not shims.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${HGS_TEST_BIN:?Provide the CLI to test}"
: "${HGS_CLAUDE_TEST_BIN:?Provide the Claude executable}"
: "${HGS_CODEX_TEST_BIN:?Provide the Codex executable}"
[[ ${ZERUS_TEST_DISPOSABLE_HOOKS:-0} == 1 ]] || {
    echo 'This fixture requires a separate simulated owner in a private home.' >&2
    exit 2
}
for tool in "$HGS_TEST_BIN" "$HGS_CLAUDE_TEST_BIN" "$HGS_CODEX_TEST_BIN"; do
    test -f "$tool" && test -x "$tool" || exit 2
    sha256sum "$tool"
done
# Keep the owner process ancestry visible. Nested Bubblewrap needs a
# working procfs to isolate the actual desktop guest. The network has lo only.
exec bwrap --unshare-net --unshare-ipc --unshare-uts --die-with-parent --clearenv \
    --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib /lib64 \
    --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group --ro-bind /etc/hosts /etc/hosts \
    --dev /dev --proc /proc --tmpfs /tmp --dir /tmp/home --chdir /fixture \
    --ro-bind tests /fixture/tests --ro-bind scripts/extensions/provider_lab /fixture/scripts/extensions/provider_lab \
    --ro-bind examples/whitewh/whitewh.py /fixture/examples/whitewh/whitewh.py \
    --ro-bind "$(realpath "$HGS_TEST_BIN")" /fixture/hgs \
    --ro-bind "$(realpath "$HGS_CLAUDE_TEST_BIN")" /fixture/claude \
    --ro-bind "$(realpath "$HGS_CODEX_TEST_BIN")" /fixture/codex \
    --setenv PATH /usr/bin:/bin --setenv HOME /tmp/home --setenv TMPDIR /tmp --setenv LANG C.UTF-8 \
    --setenv HGS_CODEX_TEST_BIN /fixture/codex --setenv HGS_CLAUDE_TEST_BIN /fixture/claude \
    --setenv ZERUS_TEST_DISPOSABLE_HOOKS 1 --setenv ZERUS_TEST_WHITEWH_NATIVE 1 --setenv HGS_TEST_BIN /fixture/hgs \
    /bin/bash -ec '/fixture/codex --version; /fixture/claude --version; python3 -B tests/test_whitewh_model_native.py -v'
