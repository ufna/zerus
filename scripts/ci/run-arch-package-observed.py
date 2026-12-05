#!/usr/bin/env python3
"""Run the Arch package build with best-effort, live CI diagnostics."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile


OBSERVER = Path(__file__).with_name("arch-package-evidence.py")
OBSERVER_DRAIN_SECONDS = 3


def warn(message):
    print(f"::warning title=Arch package observer::{message}", flush=True)


def stop_observer(observer):
    try:
        os.killpg(observer.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    return observer.wait()


def run(args):
    build = ["bash", "scripts/build-arch-package.sh", *args]
    try:
        spool = tempfile.TemporaryDirectory(prefix="arch-package-observer-")
        log = Path(spool.name) / "output.log"
        log.touch()
    except OSError:
        warn("Cannot create the diagnostic spool. Running the package without diagnostics.")
        return subprocess.call(build, stderr=subprocess.STDOUT)

    with spool:
        # Keep the original output and status independent from the reader.
        # GNU tee keeps writing stdout even if the diagnostic file fails.
        producer = subprocess.Popen([
            "bash", "-c",
            'log=$1; shift; "$@" 2>&1 | tee --output-error=warn "$log"; exit "${PIPESTATUS[0]}"',
            "arch-package", str(log), *build,
        ])
        try:
            observer = subprocess.Popen([
                "bash", "-o", "pipefail", "-c",
                'tail -n +1 -s 0.1 --pid="$1" -f "$2" | "$3" "$4" --evidence-only',
                "arch-observer", str(producer.pid), str(log), sys.executable, str(OBSERVER),
            ], start_new_session=True)
        except OSError:
            warn("Cannot start the diagnostic observer.")
            return producer.wait()

        try:
            status = producer.wait()
            try:
                observed = observer.wait(timeout=OBSERVER_DRAIN_SECONDS)
            except subprocess.TimeoutExpired:
                stop_observer(observer)
                warn("Diagnostics did not finish within three seconds after the package exited.")
            else:
                if observed:
                    warn(f"Diagnostics exited {observed}.")
        finally:
            if observer.poll() is None:
                stop_observer(observer)
        return status


if __name__ == "__main__":
    def cancelled(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, cancelled)
    sys.exit(run(sys.argv[1:]))
