#!/usr/bin/env python3
"""Time a private worker's directory witness after unrelated and racing writes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import runpy
import sqlite3
import sys
import tempfile
import threading
import time


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "tests"))
from test_listing_index import ListingIndex

scale = runpy.run_path(str(HERE / "watch-scale.py"))
process_cpu = runpy.run_path(str(HERE / "live-status.py"))["process_cpu"]


def sample(state, expected):
    """Return readiness and the exact generation only once the root stamp matches."""
    db = state / "listing-metadata/certified/index.sqlite3"
    try:
        with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True, timeout=.1)) as cx:
            cx.execute("BEGIN")
            row = cx.execute(
                "SELECT m.generation,m.revision,g.dirs FROM meta m JOIN generations g "
                "ON m.generation=g.generation WHERE m.id=1 AND m.ready=1 AND g.complete=1"
            ).fetchone()
            if not row:
                return False, None
            stamp = json.loads(row[2])[0]
            if stamp[2] * 10**9 + stamp[3] != state.stat().st_mtime_ns:
                return True, None
            sources = cx.execute("SELECT source FROM snapshots WHERE generation=? LIMIT 32", (row[0],))
            actual = {r[0] for r in sources}
            if actual != expected:
                raise RuntimeError(f"Generation {row[0]}, revision {row[1]} has a current directory "
                                   f"witness but {len(expected - actual)} missing and "
                                   f"{len(actual - expected)} unexpected sources")
            return True, row[:2]
    except sqlite3.OperationalError as error:
        if not db.exists() or "locked" in str(error) or "no such table" in str(error):
            return None, None
        raise


def trial(root, cli, rounds, overlap, fence):
    fixture = ListingIndex()
    fixture.setUp(root=root)
    state = fixture.state
    expected = {fixture.saved(i)[1].name for i in range(8)}
    marker = state / "listing-metadata/.hgs-display-barrier"
    env = dict(fixture.env, ZERUS_WATCH_PROFILE="1")
    fence.wait(timeout=55)
    with scale["counted_worker"](cli, env, root, 15) as (worker, log):
        def wait():
            start = time.monotonic()
            unavailable = False
            while time.monotonic() - start < 30 and worker.poll() is None:
                ready, cut = sample(state, expected)
                unavailable |= ready is False
                if cut:
                    return dict(ms=round(1000 * (time.monotonic() - start)), cut=cut,
                                saw_unready=unavailable)
                time.sleep(.07)
            raise RuntimeError("No current directory witness in 30 seconds")

        def counts():
            result = scale["last_counter"](log, scale["WORKER_ACCOUNTING"])
            return {k: result[k] for k in ("censuses", "clones", "cloned_rows")}

        initial = wait()
        initial["worker_cpu_ms"] = round(1000 * process_cpu(worker))
        if rounds == 0:
            return dict(initial=initial)
        time.sleep(2)
        before = counts()
        samples = []
        for i in range(rounds):
            fence.wait(timeout=55)
            previous = marker.stat().st_mtime_ns if overlap else None
            temp = state / ".tmp-presence"
            temp.write_text(json.dumps(dict(idle_seconds=500 + i, locked=True, written_at=time.time())))
            temp.replace(state / "desktop-presence.json")
            if overlap:
                deadline = time.monotonic() + 8
                while marker.stat().st_mtime_ns == previous:
                    if time.monotonic() >= deadline:
                        raise RuntimeError("Did not observe a new membership marker")
                    time.sleep(.01)
                time.sleep(.24)
                ready, cut = sample(state, expected)
                expected.add(fixture.saved(8 + i)[1].name)
            result = wait()
            if overlap:
                result["pending_before_addition"] = ready is True and cut is None
            samples.append(result)
            time.sleep(1.3)
        after = counts()
        fence.wait(timeout=55)
        addition = fixture.saved(8 + rounds)[1]
        expected.add(addition.name)
        final = wait()
        # A current directory witness must also exclude a deleted source,
        # even if its creation and removal callbacks arrive together.
        addition.unlink()
        expected.remove(addition.name)
        removed = wait()
        return dict(initial=initial, samples=samples, work=scale["counter_delta"](before, after),
                    final_addition=final, final_deletion=removed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, required=True)
    parser.add_argument("--control", type=Path)
    parser.add_argument("--rounds", type=int, default=14, help="Heartbeat count, or zero for startup only")
    parser.add_argument("--overlap", action="store_true", help="add a binding 240 ms after each Mac marker")
    args = parser.parse_args()
    if not 0 <= args.rounds <= 20 or (args.overlap and (not args.rounds or sys.platform != "darwin")):
        parser.error("Use 0–20 rounds. Overlap requires macOS and at least one heartbeat.")
    binaries = {"candidate": args.hgs}
    if args.control:
        binaries["control"] = args.control
    fence = threading.Barrier(len(binaries))

    def run(label, cli):
        try:
            with tempfile.TemporaryDirectory(prefix="zmb-") as root:
                return trial(Path(root).resolve(), cli.resolve(strict=True), args.rounds, args.overlap, fence)
        except threading.BrokenBarrierError:
            raise
        except Exception as error:
            fence.abort()
            raise RuntimeError(f"{label} failed: {error}") from error

    with ThreadPoolExecutor(len(binaries)) as pool:
        results = {key: pool.submit(run, key, cli) for key, cli in binaries.items()}
    # Surface the original assertion even when the other worker was waiting.
    for task in results.values():
        if not isinstance(task.exception(), threading.BrokenBarrierError):
            task.result()
    print(json.dumps({key: task.result() for key, task in results.items()}))


if __name__ == "__main__":
    main()
