#!/usr/bin/env python3
"""Time a private worker's directory witness after unrelated and racing writes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import runpy
import sqlite3
import subprocess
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
                "ON m.generation=g.generation WHERE m.id=1 AND m.ready=1 AND g.complete=1 AND m.revision=g.high_water"
            ).fetchone()
            if not row:
                return False, None
            stamp = json.loads(row[2])[0]
            if stamp[2] * 10**9 + stamp[3] != state.stat().st_mtime_ns:
                return True, None
            sources = cx.execute("SELECT source FROM snapshots WHERE generation=? LIMIT ?",
                                 (row[0], len(expected) + 1))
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


def watch_membership(fixture, cli, env, timeout, saved, first_id, pairs):
    """Measure consecutive edits separately from worker-only readiness."""
    watch = scale["Watch"](cli, env, fixture.root, timeout, private_log=True)
    try:
        initial = watch.first_catalog()
        if (initial["rows"] != saved or initial["unique_keys"] != saved
                or len(initial["cursors"]) != 1 or initial["listing_failures"]):
            raise RuntimeError("Incomplete initial Watch roster")
        cursor, = initial["cursors"]
        previous = watch.listing_counters("initial")
        timings = []
        for i in range(2 * pairs):
            start = time.monotonic()
            if i % 2 == 0:
                record, path = fixture.saved(first_id + i // 2)
                key = "run:" + record["run_id"]
                expected = ([key], [])
            else:
                path.unlink()
                expected = ([], [key])
            while True:
                frame = watch.next(start + timeout)
                if frame and frame.get("topic") == "catalog":
                    break
            ms = round(1000 * (time.monotonic() - start))
            cursor += 1
            if (frame["t"] != "delta" or frame["cursor"] != cursor or watch.listing_failures
                    or ([row["key"] for row in frame["upsert"]],
                        [row["key"] for row in frame["remove"]]) != expected):
                raise RuntimeError(f"Unexpected Watch membership transition at edit {i}")
            current = watch.listing_counters(f"edit-{i}")
            walks = current["counts"]["full_walks"] - previous["counts"]["full_walks"]
            edits = current["counts"].get("membership_edits", 0) - previous["counts"].get("membership_edits", 0)
            cut = previous["cut"]
            advanced = current["cut"] == dict(cut, high_water=cut["high_water"] + 1)
            timing = dict(edit="add" if i % 2 == 0 else "remove", delta_ms=ms, walks=walks,
                          membership_edits=edits, single_revision=advanced)
            walk = current["walk"]
            if walks == 1 and walk["accepted"] and 0 < walk["queued_us"] <= walk["start_us"] <= walk["finish_us"]:
                timing.update(cause=walk["cause"],
                              queue_ms=round((walk["start_us"] - walk["queued_us"]) / 1000),
                              walk_ms=round((walk["finish_us"] - walk["start_us"]) / 1000))
            timings.append(timing)
            previous = current
        watch.close()
        return timings
    finally:
        watch.stop()


def trial(root, cli, rounds, overlap, fence, saved, presence_command, settle, quiet_after, watch_pairs):
    fixture = ListingIndex()
    fixture.setUp(root=root)
    state = fixture.state
    expected = {fixture.saved(i)[1].name for i in range(saved)}
    marker = state / "listing-metadata/.hgs-display-barrier"
    env = dict(fixture.env, ZERUS_WATCH_PROFILE="1")
    timeout = 120 if saved > 10000 else 30
    # A large fixture can still be delivering creation events on macOS
    # when the new worker subscribes. Keep cold and settled trials separate.
    time.sleep(settle)
    fence.wait(timeout=timeout + 30)
    with scale["counted_worker"](cli, env, root, timeout) as (worker, log):
        def wait():
            start = time.monotonic()
            unavailable = False
            while time.monotonic() - start < timeout and worker.poll() is None:
                ready, cut = sample(state, expected)
                unavailable |= ready is False
                if cut:
                    return dict(ms=round(1000 * (time.monotonic() - start)), cut=cut,
                                saw_unready=unavailable)
                time.sleep(.07)
            raise RuntimeError(f"No current directory witness in {timeout} seconds")

        def counts():
            result = scale["last_counter"](log, scale["WORKER_ACCOUNTING"])
            return scale["listing_work"](result)

        initial = wait()
        initial["worker_cpu_ms"] = round(1000 * process_cpu(worker))
        if rounds == 0:
            return dict(initial=initial)
        time.sleep(2)
        before = counts()
        samples = []
        prior = before
        for i in range(rounds):
            if i == quiet_after:
                # Keep the original worker, stream and files for the warm half.
                time.sleep(30)
            fence.wait(timeout=timeout + 30)
            root_stamp = state.stat().st_mtime_ns
            previous = marker.stat().st_mtime_ns if overlap else None
            cpu = process_cpu(worker)
            presence = dict(idle_seconds=500 + i, locked=True)
            if presence_command:
                subprocess.run([cli, "presence", "set", "--json"], cwd=root, env=fixture.env,
                               input=json.dumps(presence), text=True, check=True, timeout=15,
                               stdout=subprocess.DEVNULL)
            else:
                temp = state / ".tmp-presence"
                temp.write_text(json.dumps(presence | dict(written_at=time.time())))
                temp.replace(state / "desktop-presence.json")
            if overlap and root_stamp != state.stat().st_mtime_ns:
                deadline = time.monotonic() + 8
                while marker.stat().st_mtime_ns == previous:
                    if time.monotonic() >= deadline:
                        raise RuntimeError("Did not observe a new membership marker")
                    time.sleep(.01)
            if overlap:
                time.sleep(.24)
                ready, cut = sample(state, expected)
                expected.add(fixture.saved(saved + i)[1].name)
            result = wait()
            result["root_changed"] = root_stamp != state.stat().st_mtime_ns
            if presence_command:
                path = state / "presence-v1/desktop-presence.json"
                if not path.exists():
                    path = state / "desktop-presence.json"
                data = json.loads(path.read_bytes())
                if any(data.get(k) != v for k, v in presence.items()):
                    raise RuntimeError("Presence write was not visible")
            result["worker_cpu_ms"] = round(1000 * (process_cpu(worker) - cpu))
            if overlap:
                result["pending_before_addition"] = ready is True and cut is None
            samples.append(result)
            time.sleep(1.3)
            result["settled_cpu_ms"] = round(1000 * (process_cpu(worker) - cpu))
            current = counts()
            result["work"] = scale["counter_delta"](prior, current)
            prior = current
        after = counts()
        fence.wait(timeout=timeout + 30)
        cpu = process_cpu(worker)
        addition = fixture.saved(saved + rounds)[1]
        expected.add(addition.name)
        final = wait()
        final["worker_cpu_ms"] = round(1000 * (process_cpu(worker) - cpu))
        time.sleep(.25)
        added = counts()
        final["work"] = scale["counter_delta"](after, added)
        # A current directory witness must also exclude a deleted source,
        # even if its creation and removal callbacks arrive together.
        cpu = process_cpu(worker)
        addition.unlink()
        expected.remove(addition.name)
        removed = wait()
        removed["worker_cpu_ms"] = round(1000 * (process_cpu(worker) - cpu))
        time.sleep(.25)
        removed["work"] = scale["counter_delta"](added, counts())
        result = dict(initial=initial, samples=samples, work=scale["counter_delta"](before, after),
                      final_addition=final, final_deletion=removed)
        if watch_pairs:
            result["watch"] = watch_membership(fixture, cli, env, timeout, saved, saved + rounds + 1, watch_pairs)
        return result


def check_stable(result):
    """Only the heartbeat interval must retain its cut. Real edits follow it."""
    work = result["work"]
    if work["censuses"] or work["clones"] or work["cloned_rows"] or work.get("feed_restarts"):
        raise RuntimeError(f"Heartbeat rebuilt the candidate index: {work}")
    for sample in result["samples"]:
        if sample["saw_unready"] or sample["cut"] != result["initial"]["cut"]:
            raise RuntimeError(f"Heartbeat interrupted the candidate index: {sample}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, required=True)
    parser.add_argument("--control", type=Path)
    parser.add_argument("--saved", type=int, default=8, help="Saved bindings per private worker")
    parser.add_argument("--settle", type=int, default=0, help="Seconds after creating the fixture before subscribing")
    parser.add_argument("--quiet-after", type=int, help="Leave the same worker running for 30 seconds after N writes")
    parser.add_argument("--presence-command", action="store_true", help="Publish with the actual CLI")
    parser.add_argument("--require-isolated", action="store_true",
                        help="Also require each presence command to preserve the binding root stamp")
    parser.add_argument("--require-stable", action="store_true",
                        help="Fail if the candidate rebuilds or loses readiness during heartbeats")
    parser.add_argument("--require-point-edits", action="store_true",
                        help="Require a single ready revision without copies for each isolated edit")
    parser.add_argument("--require-watch-edits", action="store_true",
                        help="Require a single applied revision and no new walk for each Watch edit")
    parser.add_argument("--watch-pairs", type=int, default=0,
                        help="After worker checks, time up to 10 add/remove pairs through Watch")
    parser.add_argument("--rounds", type=int, default=14, help="Heartbeat count, or zero for startup only")
    parser.add_argument("--overlap", action="store_true",
                        help="add a binding 240 ms after each Mac marker or isolated presence write")
    args = parser.parse_args()
    if not 0 <= args.watch_pairs <= 10 or (args.watch_pairs and (args.overlap or not args.rounds)):
        parser.error("--watch-pairs requires 0–10 pairs and non-overlapping heartbeat rounds")
    if args.require_watch_edits and not args.watch_pairs:
        parser.error("--require-watch-edits needs --watch-pairs")
    if args.require_point_edits and not args.require_stable:
        parser.error("--require-point-edits needs --require-stable")
    if args.require_isolated and not (args.presence_command and args.require_stable):
        parser.error("--require-isolated needs --presence-command and --require-stable")
    if not 1 <= args.saved <= 100000:
        parser.error("Use 1–100000 saved bindings")
    if not 0 <= args.settle <= 120:
        parser.error("Use 0–120 seconds of fixture settling time")
    if args.quiet_after is not None and not 0 < args.quiet_after < args.rounds:
        parser.error("--quiet-after needs at least one write before and after the pause")
    if args.require_stable and (args.overlap or not args.rounds):
        parser.error("--require-stable requires heartbeats without overlapping additions")
    if not 0 <= args.rounds <= 20 or (args.overlap and (not args.rounds or sys.platform != "darwin")):
        parser.error("Use 0–20 rounds. Overlap requires macOS and at least one heartbeat.")
    binaries = {"candidate": args.hgs}
    if args.control:
        binaries["control"] = args.control
    fence = threading.Barrier(len(binaries))

    def run(label, cli):
        try:
            with tempfile.TemporaryDirectory(prefix="zmb-") as root:
                return trial(Path(root).resolve(), cli.resolve(strict=True), args.rounds, args.overlap,
                             fence, args.saved, args.presence_command, args.settle, args.quiet_after, args.watch_pairs)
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
    print(json.dumps({key: task.result() for key, task in results.items()}), flush=True)
    if args.require_stable:
        check_stable(results["candidate"].result())
    if args.require_point_edits:
        result = results["candidate"].result()
        generation, revision = result["initial"]["cut"]
        for key in ("final_addition", "final_deletion"):
            sample = result[key]
            revision += 1
            if (sample["saw_unready"] or tuple(sample["cut"]) != (generation, revision)
                    or any(sample["work"].values())):
                raise RuntimeError(f"{key} did not publish one isolated revision: {sample}")
    if args.require_watch_edits:
        for edit in results["candidate"].result()["watch"]:
            if edit["walks"] or edit["membership_edits"] != 1 or not edit["single_revision"]:
                raise RuntimeError(f"Watch did not apply exactly one membership edit: {edit}")
    if args.require_isolated and any(s["root_changed"] for s in results["candidate"].result()["samples"]):
        raise RuntimeError("Presence changed the session directory stamp")


if __name__ == "__main__":
    main()
