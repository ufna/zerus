import contextlib
import json
import os
from pathlib import Path
import runpy
import sqlite3
import subprocess
import tempfile
import threading
import unittest
import uuid
from unittest import mock


bench = runpy.run_path(str(Path(__file__).with_name("live-status.py")))


class LiveStatusStages(unittest.TestCase):
    def test_bounded_launch_reports_match_by_sequence_and_preserve_legacy_frames(self):
        read = bench["live_report"]
        pending = {}
        frame = dict(seq=1, frame=2, withDetails=True)
        detail = dict(seq=1, frameDetails=dict(totals=dict(batches=7)))
        legacy = dict(seq=1, frame=2, totals=dict(batches=7))
        self.assertEqual(read(json.dumps(legacy), pending), legacy)
        for a, b in [(frame, detail), (detail, frame)]:
            self.assertIsNone(read(json.dumps(a), pending))
            self.assertEqual(read(json.dumps(b), pending), legacy)
            self.assertEqual(pending, {})
        for i in range(1, 5):
            self.assertIsNone(read(json.dumps(dict(frame, seq=i)), pending))
        with self.assertRaises(RuntimeError):
            read(json.dumps(dict(detail, seq=5)), pending)
        with self.assertRaises(RuntimeError):
            read(json.dumps(frame), pending)
        with self.assertRaisesRegex(RuntimeError, "truncated"):
            read('{"seq":1,"frame":', pending)
        messages = bench["Reports"]()
        messages.put_nowait(RuntimeError("bad line"))
        with self.assertRaisesRegex(RuntimeError, "bad line"):
            messages.get_nowait()

    def test_baseline_excludes_cut_and_does_not_infer_missing_reasons(self):
        baseline = bench["baseline_work"]
        self.assertIsNone(baseline((1, 0, None)))
        old = dict(cloned_rows=16, cut={"epoch": "private"})
        self.assertEqual(baseline((1, 0, old)), {"cloned_rows": 16})
        counts = dict(old, censuses={"stream_start": 2, "feed_restart": 4}, clones={})
        self.assertEqual(baseline((1, 0, counts)), dict(cloned_rows=16, censuses=counts["censuses"], clones={}))

    def test_recovery_requires_both_observed_gap_and_last_walk_when_requested(self):
        check = bench["check_recovery"]
        initial = dict(scheduled={"revision_gap": 1}, coalesced={})
        cpu = dict(after_seconds=1.5, last_walk_accepted=True)
        work = dict(validated=1, timeouts=3)
        check(initial, initial, cpu, {}, work, False)
        with self.assertRaisesRegex(RuntimeError, 'did not observe.*"observed_gap": false'):
            check(initial, initial, cpu, {}, work, True)
        late = dict(initial, coalesced={"revision_gap": 1})
        check(initial, late, cpu, {}, work, True)
        with self.assertRaisesRegex(RuntimeError, 'Missing the final walk sample'):
            check(initial, late, {}, {}, work, True)
        cpu["last_walk_accepted"] = False
        with self.assertRaisesRegex(RuntimeError, 'No accepted replacement.*"observed_gap": true.*"timeouts": 3'):
            check(initial, late, cpu, {}, work, True)

    def test_preparation_waits_for_a_new_accepted_walk_and_keeps_checking_late_rows(self):
        prepare = bench["prepare_replacement"]
        current = {"walk": {"start_us": 11, "accepted": True}}
        failed = {"walk": {"start_us": 12, "accepted": False}}
        accepted = {"walk": {"start_us": 13, "accepted": True}}
        watch, check = mock.Mock(), mock.Mock()
        watch.listing_counters.side_effect = [current, failed, accepted]
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench["time"], "sleep"):
            root = Path(tmp)
            (root / "state").mkdir()
            self.assertIs(prepare(watch, root, current, check), accepted)
            self.assertEqual((root / "state/favorites.json").read_text(), "{}")
            for call in watch.listing_counters.call_args_list:
                self.assertIs(call.kwargs["check_catalog"], check)
            with mock.patch.object(bench["time"], "monotonic", side_effect=[100, 141]):
                with self.assertRaisesRegex(RuntimeError, "No replacement accepted"):
                    prepare(watch, root, current, check)

    def test_snapshot_trigger_waits_for_progress_in_a_new_copy_and_preserves_bindings(self):
        start = bench["start_snapshot_copy"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            scale = runpy.run_path(str(Path(__file__).with_name("search-scale.py")))
            scale["generate"](root, 41, 0, with_jobs=False)
            state = root / "state"
            files = {path: (path.stat().st_ino, path.read_bytes()) for path in state.glob("*.json")}
            directory = state / "listing-metadata/certified"
            directory.mkdir(parents=True)
            with contextlib.closing(sqlite3.connect(directory / "index.sqlite3", isolation_level=None)) as db:
                db.executescript("""
                    CREATE TABLE meta(id, serial, ready);
                    CREATE TABLE scan(id, generation, base, phase, after_key);
                    INSERT INTO meta VALUES (1, 8, 1);
                    INSERT INTO scan VALUES (1, 8, 7, 6, 'old');
                """)
                worker = object()
                calls = []

                def poll(check, children):
                    self.assertEqual(children, [worker])
                    self.assertIsNone(check())
                    calls.append(check)
                    if len(calls) == 1:
                        db.execute("DELETE FROM scan")
                        return check()
                    db.execute("INSERT INTO scan VALUES (1, 8, 7, 6, 'old')")
                    self.assertIsNone(check())
                    db.execute("UPDATE scan SET generation=9, phase=5")
                    self.assertIsNone(check())
                    db.execute("UPDATE scan SET phase=6, after_key=''")
                    self.assertIsNone(check())
                    db.execute("UPDATE scan SET after_key='new'")
                    return check()

                with mock.patch.dict(start.__globals__, wait_for=poll):
                    self.assertEqual(start(root, worker), 9)
            self.assertEqual(len(files), 41)
            self.assertEqual(sum(p.stat().st_ino != ino for p, (ino, _) in files.items()), 40)
            for path, (_, data) in files.items():
                self.assertEqual(path.read_bytes(), data)

    def test_copy_trigger_precedes_each_ready_group_and_excludes_tool_starts(self):
        transitions = bench["transitions"]
        args = mock.Mock(events=4, tool_events=True, tool_exits=True, hook_locks=True, jitter=False,
                         journal=True, hold_state_ms=0, hold_publisher_ms=0, verbose=False)
        fixture = mock.Mock(root=Path("/fixture"))
        journal = mock.Mock(times={})
        worker = object()
        order = []
        fixture.t.side_effect = lambda *command: order.append(command[-2])

        def copy(root, child):
            self.assertEqual(root, fixture.root)
            self.assertIs(child, worker)
            order.append("copy")

        with mock.patch.dict(transitions.__globals__, start_snapshot_copy=copy, binding_file=mock.Mock(),
                             verify_tools=mock.Mock()):
            list(transitions(args, fixture, {"agent": {"run_id": "run"}}, {}, journal=journal, copy_worker=worker))
        self.assertEqual(order, ["bench-tool-start", "copy", "bench-tool-stop-locks"] * 2)

    def test_publisher_intervals_keep_whole_run_totals_and_discard_gap_identities(self):
        trace = bench["PublisherTrace"]()
        retry = b"1 retry_absorbed open publisher_busy 2100 -"
        trace.record(retry)
        trace.begin_group()
        trace.record(b"2 gap prepare retry_exhausted 5 unused")
        trace.record(b"1 gap prepare retry_exhausted invalid unused")
        trace.record(b"1 gap prepare retry_exhausted 50123 private-nonce")
        trace.record(retry)
        group = trace.end_group()
        trace.record(retry)
        trace.begin_group()
        self.assertEqual(trace.end_group(), {"counts": {}, "max_wait_us": 0, "total_wait_us": 0})
        self.assertEqual(group, {
            "counts": {"retry_absorbed/open/publisher_busy": 1, "gap/prepare/retry_exhausted": 1},
            "max_wait_us": 50123, "total_wait_us": 52223,
        })
        self.assertEqual(trace.totals, {
            "counts": {"retry_absorbed/open/publisher_busy": 3, "gap/prepare/retry_exhausted": 1},
            "max_wait_us": 50123, "total_wait_us": 56423,
        })

    def test_publisher_intervals_bound_distinct_labels(self):
        trace = bench["PublisherTrace"]()
        trace.begin_group()
        for i in range(40):
            trace.record(f"1 gap prepare cause{i} 1 -".encode())
        trace.record(b"1 gap prepare cause0 2 -")
        group = trace.end_group()
        self.assertEqual(group, trace.totals)
        self.assertEqual(len(group["counts"]), 32)
        self.assertEqual(group["counts"]["gap/prepare/cause0"], 2)
        self.assertEqual(group["total_wait_us"], 42)

    def test_pressure_uses_interval_totals_for_some_stalls(self):
        sample = bench["pressure_sample"]
        delta = bench["pressure_percent"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("cpu", "io", "memory"):
                (root / name).write_text("some avg10=98 total=1000\nfull avg10=8 total=20\n")
            _, before = sample(root)
            (root / "cpu").write_text("some avg10=92 total=126000\n")
            _, after = sample(root)
            self.assertEqual(delta((0, before), (500_000_000, after)),
                             dict(cpu_some_pct=25, io_some_pct=0, memory_some_pct=0))
            with self.assertRaises(RuntimeError):
                delta((0, after), (1, before))
            (root / "cpu").write_text("full avg10=8 total=20\n")
            with self.assertRaises(RuntimeError):
                sample(root)

    @unittest.skipUnless(os.name == "posix", "private tmux shell shim")
    def test_only_the_first_armed_watch_listing_consumes_the_delay(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            tmux = root / "tmux"
            tmux.write_text("#!/bin/sh\nexit 0\n")
            env = dict(os.environ)
            env.pop("ZERUS_BENCH_WATCH_CLIENTS", None)
            watch_env = env.copy()
            calls = bench["count_tmux_clients"](mock.Mock(root=root, bin=root), watch_env, 1)
            listing = [tmux, "list-clients", "-F", "format", ";", "display-message"]
            subprocess.run(listing, env=watch_env, check=True)
            calls.with_suffix(".pause").touch()
            subprocess.run(listing, env=env, check=True)
            subprocess.run([tmux, "list-clients"], env=watch_env, check=True)
            self.assertTrue(calls.with_suffix(".pause").exists())
            subprocess.run(listing, env=watch_env, check=True)
            calls.with_suffix(".seen").unlink()
            subprocess.run(listing, env=watch_env, check=True)
            self.assertFalse(calls.with_suffix(".seen").exists())
            self.assertEqual(calls.read_bytes(), b"oooo")

    def test_profile_boundary_ignores_complete_and_partial_output_after_the_ping(self):
        scale = runpy.run_path(str(Path(__file__).with_name("watch-scale.py")))
        prefix = b"ZERUS_WATCH_COUNTERS="
        first = b"x" * 70000 + b"\n" + prefix + b'{"cut":1}\n'
        second = first + b"page\n" + prefix + b'{"cut":2}\n'
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "watch-stderr"
            log.write_bytes(second + b"page\n" + prefix + b"{")
            self.assertEqual(scale["last_counter_record"](log, prefix), ({"cut": 2}, len(second)))
            self.assertEqual(scale["last_counter_record"](log, prefix, cut=1), ({"cut": 1}, len(first)))
            self.assertIsNone(scale["last_counter"](log, prefix, cut=3))

    def test_walk_work_separates_timeouts_partial_reads_and_validation(self):
        def marker(stage, outcome, retries=0, at=0, duration=0):
            entry = dict(stage=stage, outcome=outcome, start_wait_count=retries, start_ms=at, finish_ms=at + duration)
            return b"ZERUS_WATCH_WALK=" + json.dumps(entry).encode() + b"\n"

        page = b"watch-page rows=512 page_ms=7 total_ms=7 next=true\n"
        initial = marker("start", "admitted") + page + marker("finish", "validated", at=5000)
        initial += b"ZERUS_WATCH_REFRESH_UNAVAILABLE=saved_check\n"
        active = (marker("start", "timeout", 6, 299999, 391) + marker("start", "admitted", 2, 300000) + page
                  + marker("start", "yielded", at=307000, duration=7)
                  + marker("start", "admitted", at=310000) + b"watch-page rows=20 page_ms=5 total_ms=5 next=false\n"
                  + marker("finish", "publication_pending") + b"ZERUS_WATCH_COUNTERS={}\n")
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "watch-stderr"
            log.write_bytes(initial + active + marker("start", "admitted", at=310001) + page
                            + marker("finish", "validated", at=311000))
            start, end = len(initial), len(initial + active)
            work, replacements = bench["walk_work"](log, start, end, log.stat().st_size)
            self.assertEqual(work,
                             dict(admitted=2, timeouts=1, yielded=1, refused=0, admission_retries=8, admission_ms=398,
                                  pages=2, rows=532, final_pages=1, validated=0))
            self.assertEqual(replacements, dict(work, admitted=3, pages=3, rows=1044,
                                                validated=1, starts_by_window=[1, 2, 2], unavailable_saved_check=1))
            with self.assertRaises(RuntimeError):
                bench["walk_work"](log, start, end, log.stat().st_size - 1)

    def test_state_contention_starts_after_the_journal_and_ends_before_stop(self):
        transitions = bench["transitions"]
        args = mock.Mock(events=2, tool_events=True, tool_exits=False, jitter=False,
                         journal=True, hold_state_ms=620, hold_publisher_ms=0)
        fixture = mock.Mock(root=Path("/fixture"))
        journal = mock.Mock(times={})
        order = []
        fixture.t.side_effect = lambda *command: order.append(command[-2])
        journal.read.side_effect = lambda limit: order.append("journal") or ([object()], 1, {})

        @contextlib.contextmanager
        def hold(path, milliseconds):
            self.assertEqual((path, milliseconds), (fixture.root / "state/.lock", 620))
            order.append("hold")
            yield
            order.append("release")

        with mock.patch.dict(transitions.__globals__, hold_gate=hold, binding_file=mock.Mock(),
                             verify_tools=mock.Mock()):
            for _, _, status, _ in transitions(args, fixture, {"agent": {"run_id": "run"}}, {}, journal=journal):
                order.append(status)
        self.assertEqual(order, ["bench-tool-start", "journal", "hold", "working", "release",
                                 "bench-tool-stop", "ready"])

    def test_unrelated_writes_keep_the_directory_and_file_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "bench-noise"
            path.write_bytes(b"a")
            directory = root.stat()
            inode = path.stat().st_ino
            with bench["unrelated_writes"](path, 1) as stats:
                bench["wait_for"](lambda: stats["writes"] >= 2, [])
            self.assertEqual(root.stat().st_mtime_ns, directory.st_mtime_ns)
            self.assertEqual(path.stat().st_ino, inode)
            self.assertEqual(path.read_bytes(), b"x")
            self.assertGreater(stats["seconds"], 0)

    def test_worker_accounting_matches_one_interval_and_accepts_legacy(self):
        delta = bench["accounting_delta"]
        old = dict(worker_started_at=10, cloned_rows=100, clones={"gap": 1}, censuses={"stream_start": 1})
        new = dict(old, cloned_rows=310, clones={"gap": 1, "deadline": 2})
        self.assertEqual(delta(old, new), dict(cloned_rows=210, clones={"deadline": 2}, censuses={}))
        details = dict(new, feed_restarts={"must_scan": 2, "queue_full": 1})
        self.assertEqual(delta(dict(old, feed_restarts={"must_scan": 1}), details)["feed_restarts"],
                         {"must_scan": 1, "queue_full": 1})
        with self.assertRaises(RuntimeError):
            delta(old, details)
        self.assertEqual(delta({"cloned_rows": 1}, {"cloned_rows": 2}), {"cloned_rows": 1})
        for invalid in [dict(new, worker_started_at=11), dict(new, cloned_rows=40),
                        dict(new, clones={}), dict(new, clones={"gap": 0}),
                        dict(new, censuses=None), dict(new, cloned_rows=True)]:
            with self.assertRaises(RuntimeError):
                delta(old, invalid)

    def test_group_lock_cost_includes_all_sessions_and_omits_incomplete_details(self):
        sample = dict(acquired=10, wait=8, held=2, terminal=.1, publish=1.5,
                      prepare=.1, reserve=.5, file_sync=.25, dir_sync=.25)
        locks = {"a": [sample, dict(sample, acquired=12)],
                 "b": [dict(sample, acquired=14), dict(sample, acquired=16, reserve=1)]}
        metrics = bench["group_locks"](locks, "a", None)
        self.assertEqual(metrics["hooks_held"], 8)
        self.assertEqual(metrics["hooks_reserve"], 2.5)
        self.assertEqual(metrics["hooks_file_sync"], 1)
        self.assertEqual(metrics["hooks_dir_sync"], 1)
        self.assertNotIn("hooks_wait", metrics)
        del locks["b"][1]["reserve"]
        self.assertNotIn("hooks_reserve", bench["group_locks"](locks, "a", None))

    def test_only_requested_saved_sessions_require_canonical_reads(self):
        generate = runpy.run_path(str(Path(__file__).with_name("search-scale.py")))["generate"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            generate(root, 3, 1, with_jobs=False, canonical_saved=2)
            saved = sorted((json.loads(p.read_bytes()) for p in (root / "state").glob("*.json")),
                           key=lambda record: record["updated"])
            self.assertEqual([row.get("pausing") for row in saved], [False, False, None])
            archive = next((root / "state/archives").glob("*.json"))
            self.assertNotIn("pausing", json.loads(archive.read_bytes()))

    def test_publication_timings_are_optional_and_bounded_by_the_write(self):
        parse = bench["hook_lock_sample"]
        base = dict(acquired_us=2000, wait_us=500, held_us=1000, recovery_us=50, terminal_us=250, publish_us=500)
        self.assertNotIn("file_sync", parse(base, 1000000, 4000000, 1))
        full = dict(base, prepare_us=100, reserve_us=100, file_sync_us=200, dir_sync_us=100)
        self.assertEqual(parse(full, 1000000, 4000000, 1)["file_sync"], .2)
        for bad in (dict(base, dir_sync_us=0), dict(full, file_sync_us=201),
                    dict(full, reserve_us=-1), dict(full, dir_sync_us=False)):
            with self.assertRaises(RuntimeError):
                parse(bad, 1000000, 4000000, 1)

    def test_hook_locks_are_paired_to_the_run_and_clipped_to_the_read(self):
        sample = dict(acquired_us=2000, wait_us=500, held_us=1000, recovery_us=50, terminal_us=250, publish_us=500)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "events.sqlite3"
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY)")
            a, b = str(uuid.uuid4()), str(uuid.uuid4())
            journal = bench["HookJournal"](path, {"a": dict(run_id=a), "b": dict(run_id=b)}, True)

            def receipt(run, samples):
                (root / ("tool-exits-" + run)).write_text(json.dumps([1_000_000, 5_000_000, 9_000_000, samples]))

            stop = dict(sample, acquired_us=6000)
            receipt(a, [sample, stop])
            receipt(b, [dict(sample, acquired_us=3000), dict(stop, acquired_us=7000)])
            journal.exits(root, 1, locks=True)
            self.assertEqual(journal.times["post_wait"], [.5, .5])
            self.assertEqual(journal.times["stop_terminal"], [.25, .25])
            group = bench["group_locks"]
            metrics = group(journal.locks, b, dict(focus_dispatch=1.5, focus_read=5))
            self.assertEqual(metrics["focus_stop_acquired"], 6)
            self.assertEqual(metrics["hooks_held"], 4)
            self.assertEqual(metrics["hooks_terminal"], 1)
            self.assertEqual(metrics["hooks_publish"], 2)
            self.assertNotIn("hooks_reserve", metrics)
            self.assertEqual(metrics["hooks_during_read"], 3)
            self.assertNotIn("hooks_during_read", group(journal.locks, a, None))
            for samples in ([stop], [sample, stop, stop], [stop, sample], [dict(sample, held_us=799), stop],
                            [dict(sample, wait_us=1001), stop], [dict(sample, terminal_us=-1), stop]):
                receipt(a, samples)
                with self.assertRaises(RuntimeError):
                    journal.exits(root, 1, locks=True)

    def test_only_declared_untracked_terminals_may_send_late_inventory_updates(self):
        check = bench["check_late_delta"]
        row = dict(key="name:unrelated0", row={})
        frame = dict(t="delta", upsert=[row])
        check(frame, {"run:a"}, "idle", {"name:unrelated0"})
        with self.assertRaises(RuntimeError):
            check(frame, {"run:a"}, "idle")
        for field in ("run_id", "activity"):
            row["row"] = {field: "unexpected"}
            with self.assertRaises(RuntimeError):
                check(frame, {"run:a"}, "idle", {"name:unrelated0"})

    def test_watch_tracks_only_configured_peers_and_still_requires_the_focus_activity(self):
        check = bench["check_late_delta"]
        keys = {"run:a", "run:b"}
        peers = {"run:b": "idle"}

        def frame(key, activity):
            return dict(t="delta", upsert=[dict(key=key, row=dict(activity=activity))])

        check(frame("run:b", "busy"), keys, "idle", peers=peers)
        self.assertEqual(peers, {"run:b": "busy"})
        for key, activity in (("run:b", "missing"), ("run:a", "busy"), ("run:c", "idle")):
            with self.assertRaises(RuntimeError):
                check(frame(key, activity), keys, "idle", peers=peers)
        check(frame("run:b", "idle"), keys, "busy", peers=peers)
        self.assertEqual(peers, {"run:b": "idle"})
        peers.clear()
        with self.assertRaises(RuntimeError):
            check(frame("run:b", "busy"), keys, "idle", peers=peers)

    def test_one_run_can_match_across_split_polls_and_reads(self):
        classify = bench["focus_times"]
        before = dict(focus=dict(changes=2), counts=dict(row_refreshes=5))
        focus = dict(polls=[[90, 100, 2000], [100, 104, 6000], [104, 120, 11000]],
                     changes=3, refresh=7, busy=False, start_us=8000, finish_us=12000, wait_us=1500)
        after = dict(focus=focus, counts=dict(row_refreshes=8))
        args = ("idle", 3, 13, 104, 4)
        stages = dict(focus_dispatch=5, focus_read=4, focus_lock=1.5, focus_delivery=1)
        self.assertEqual(classify(before, after, *args),
                         dict(stages, focus_journal_to_poll=2, focus_poll_to_read=2))
        # A read can beat its own poll. Never borrow another event's time.
        self.assertEqual(classify(before, after, "idle", 3, 13, 105, 7), stages)
        self.assertEqual(classify(before, after, "idle", 3, 13, 121, 7), stages)
        no_lock_clock = dict(after, focus=dict(focus, wait_us=None))
        self.assertNotIn("focus_lock", classify(before, no_lock_clock, *args))
        self.assertIsNone(classify({}, {}, *args))
        for change in (dict(changes=2), dict(changes=4), dict(refresh=5), dict(refresh=9),
                       dict(busy=True), dict(start_us=2000), dict(finish_us=14000), dict(wait_us=5000)):
            self.assertIsNone(classify(before, dict(after, focus=focus | change), *args))

    def test_exit_times_wait_for_every_current_run_and_separate_each_hook(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "events.sqlite3"
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY)")
            runs = {name: {"run_id": str(uuid.uuid4())} for name in ("a", "b")}
            journal = bench["HookJournal"](path, runs, True)
            a, b = [root / ("tool-exits-" + run["run_id"]) for run in runs.values()]
            a.write_text(json.dumps([2_000_000, 6_000_000, 8_000_000]))
            b.write_text(json.dumps([0, 100, 200]))

            def update(_):
                b.write_text(json.dumps([3_000_000, 5_000_000, 9_000_000]))

            with mock.patch("time.sleep", side_effect=update) as retry:
                journal.exits(root, 1)
            retry.assert_called_once()
            self.assertEqual(journal.times["last_post_exit"], [5])
            self.assertEqual(journal.times["last_stop_exit"], [8])
            self.assertCountEqual(journal.times["post_duration"], [4, 2])
            self.assertCountEqual(journal.times["stop_duration"], [2, 4])
            first, second = [run["run_id"] for run in runs.values()]
            journal.last_by_run = {first: (10, 5), second: (11, 6)}
            completion = bench["completion_times"]
            sample = dict(watch=6, total=13)
            self.assertEqual(completion(sample, journal, first),
                             dict(stop_exit=7, journal_to_exit=2, exit_to_watch=-1, exit_to_total=6))
            self.assertEqual(completion(sample, journal, second)["exit_to_total"], 5)
            journal.last_by_run[first] = (10, 8)
            with self.assertRaises(RuntimeError):
                completion(sample, journal, first)
            b.write_text(json.dumps([3_000_000, 9_000_000, 5_000_000]))
            with self.assertRaises(RuntimeError):
                journal.exits(root, 1)

    def test_tool_membership_requires_the_same_run_and_activity(self):
        verify = bench["verify_tools"]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "binding"
            row = dict(run_id="a", activity="busy", active_tools={"bench": {}})
            path.write_text(json.dumps(row))
            verify([(path, "a")], "busy", 1)
            for change in (dict(run_id="b"), dict(activity="idle"), dict(active_tools={})):
                path.write_text(json.dumps(row | change))
                with self.assertRaises(RuntimeError):
                    verify([(path, "a")], "busy", 1)

    def test_visible_frame_and_optional_batch_must_belong_to_current_transition(self):
        measure = bench["frame_times"]
        event = dict(status="ready", seq=3, rows=100, applied=22, first=23, frame=40)
        timing = dict(received=13, decoded=14, applying=17)
        args = (3, 100, "ready", 10, 12)
        self.assertNotIn("decode", measure(event, *args))
        self.assertEqual(measure(dict(event, batch=timing), *args),
                         dict(apply=10, first_visible=13, first=1, frames=18, total=30,
                              service_to_ipc=1, decode=1, batch_wait=3, batch_apply=5))
        for change in (dict(seq=1), dict(status="working"), dict(rows=99), dict(first=21),
                       dict(batch=dict(timing, received=9)), dict(batch=dict(timing, decoded=18)),
                       dict(batch=dict(timing, applying=23))):
            with self.assertRaises(RuntimeError):
                measure(event | change, *args)

    def test_only_one_complete_overlapping_walk_is_counted(self):
        observe = bench["walk_observation"]
        before = dict(counts=dict(full_walks=5))
        after = dict(counts=dict(full_walks=6))
        self.assertIsNone(observe(before, after, 6, 11))  # Older build
        walk = dict(queued_us=2000, start_us=5000, finish_us=10500, cause="point_pending",
                    journal_seq=87, source_revision=4, accepted=False)
        after["walk"] = walk
        self.assertEqual(observe(before, after, 6, 11),
                         dict(cause="point_pending", accepted=False, source_revision=4, journal_seq=87,
                              queued_ms=-4, start_ms=-1, finish_ms=4.5, overlap_ms=4.5))
        for change in (dict(start_us=1999), dict(queued_us=0), dict(finish_us=0),
                       dict(finish_us=6000), dict(finish_us=12000)):
            self.assertIsNone(observe(before, dict(after, walk=walk | change), 6, 11))
        for count in (5, 7):
            self.assertIsNone(observe(before, dict(after, counts=dict(full_walks=count)), 6, 11))
        inflight = dict(after, walk=dict(walk, finish_us=0))
        self.assertEqual(observe(inflight, after, 6, 11), observe(before, after, 6, 11))
        inflight["walk"]["start_us"] -= 1
        self.assertIsNone(observe(inflight, after, 6, 11))

    def test_watch_read_requires_an_exact_journal_interval(self):
        classify = bench["refresh_times"]
        before = dict(last_refresh=dict(observations=5), counts=dict(row_refreshes=6, full_walks=1))
        last = dict(observations=6, journal_seq=101, seen_us=5000, start_us=7000, finish_us=10500)
        current = dict(last_refresh=last, counts=dict(row_refreshes=7, full_walks=1))
        self.assertEqual(classify(before, current, 101, 2, 11),
                         dict(journal_to_watch_poll=3, poll_to_read=2, read_to_apply=3.5, apply_to_delivery=.5))
        for change in (dict(observations=7), dict(journal_seq=102), dict(seen_us=1500),
                       dict(start_us=4000), dict(finish_us=0), dict(finish_us=12000)):
            self.assertIsNone(classify(before, dict(current, last_refresh=last | change), 101, 2, 11))
        for change in (dict(row_refreshes=6), dict(row_refreshes=8), dict(full_walks=2)):
            self.assertIsNone(classify(before, dict(current, counts=current["counts"] | change), 101, 2, 11))

    def test_synthetic_history_uses_the_existing_fixture_and_stays_before_the_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "events.sqlite3"
            with self.assertRaises(sqlite3.OperationalError):
                bench["seed_history"](path, 12)
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, name TEXT, conversation TEXT, payload TEXT)")
            bench["seed_history"](path, 12)
            journal = bench["HookJournal"](path, {"a": {"run_id": "r"}}, False)
            self.assertEqual(journal.cursor, 12)

    def test_only_same_activity_for_known_live_rows_can_follow_a_group(self):
        check = bench["check_late_delta"]
        row = dict(key="run:live", row=dict(activity="idle"))
        delta = dict(t="delta", upsert=[row], remove=[])
        check(delta, {"run:live"}, "idle")
        for change in (dict(t="snapshot"), dict(remove=["run:live"]), dict(upsert=[]),
                       dict(upsert=[row, dict(row, key="run:another")]),
                       dict(upsert=[row, dict(row, row=dict(activity="busy"))])):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                check(delta | change, {"run:live"}, "idle")

    def test_journal_checks_each_run_in_order_and_skips_earlier_groups(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "events.sqlite3"
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, payload TEXT)")

                def event(run, kind, at):
                    payload = json.dumps(dict(run_id=run, type=kind, at=at))
                    db.execute("INSERT INTO events(payload) VALUES (?)", (payload,))
                    db.commit()

                event("old", "Stop", 1)
                journal = bench["HookJournal"](path, {"a": {"run_id": "r"}, "b": {"run_id": "s"}}, True)
                event("r", "PreToolUse", 2)
                event("s", "PreToolUse", 3)
                journal.check("busy", 1500)
                event("s", "PostToolUse", 4)
                event("r", "PostToolUse", 5)
                event("r", "Stop", 6)
                with self.assertRaises(RuntimeError):
                    journal.check("idle", 3500)
                event("s", "Stop", 7)
                journal.check("idle", 3500)
                self.assertEqual(journal.times["journal_span"], [1000, 3000])
                self.assertEqual(journal.times["journal_last"], [1500, 3500])
                event("s", "Stop", 8)
                event("s", "PostToolUse", 9)
                event("r", "PostToolUse", 10)
                event("r", "Stop", 11)
                with self.assertRaises(RuntimeError):
                    journal.check("idle", 7500)

    def test_paced_hooks_cross_pages_and_never_advance_the_foreground_sample(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "events.sqlite3"
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, payload TEXT)")
                journal = bench["HookJournal"](path, {"selected": {"run_id": "r"}}, True)
                journal.background = {"bg": 0}

                def add(run, kinds):
                    db.executemany("INSERT INTO events(payload) VALUES (?)",
                                   [(json.dumps(dict(run_id=run, type=k, at=2)),) for k in kinds])
                    db.commit()

                cycle = ["PreToolUse", "PostToolUse", "Stop"]
                add("bg", cycle * 86)
                add("r", cycle[:1])
                add("bg", cycle[:1])
                journal.check("busy", 1500)
                self.assertEqual(journal.last_by_run, {"r": (259, 500)})
                self.assertEqual(journal.cursor, 260)
                add("bg", cycle[1:2])
                add("r", cycle[1:])
                journal.check("idle", 1500)
                add("bg", cycle[2:])
                self.assertEqual(journal.read(0)[2], {"bg": 261})
                add("bg", ["Stop"])
                with self.assertRaises(RuntimeError):
                    journal.read(0)
                self.assertEqual(journal.background, {"bg": 260})

    def test_paced_hooks_require_a_final_receipt_and_matching_history(self):
        run = str(uuid.uuid4())
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "events.sqlite3"
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, payload TEXT)")
            journal = bench["HookJournal"](path, {}, True)
            sent = threading.Event()
            fixture = mock.Mock(root=Path(tmp))
            fixture.t.side_effect = lambda *args: sent.set()
            with self.assertRaisesRegex(RuntimeError, "Missing background tool cycles"):
                with bench["background_load"](fixture, {"peer": {"run_id": run}}, journal, 5000):
                    self.assertTrue(sent.wait(timeout=2))
                    (fixture.root / ("tool-exits-" + run)).touch()
            fixture.t.assert_called_once_with("send-keys", "-t", "=peer:", "bench-tool-start", "Enter",
                                              "bench-tool-stop-timed", "Enter")

    def test_final_idle_cut_must_include_the_last_background_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            fixture = mock.Mock(root=Path(tmp))
            path = fixture.root / "state/listing-metadata/certified/index.sqlite3"
            path.parent.mkdir(parents=True)
            with contextlib.closing(sqlite3.connect(path)) as db:
                db.executescript("""
                    CREATE TABLE meta AS SELECT 1 id, 1 ready, 2 generation, 3 revision, 'e' epoch;
                    CREATE TABLE generations AS SELECT 2 generation, 1 complete, 3 high_water;
                    CREATE TABLE snapshots(generation INTEGER, seed TEXT, stamp TEXT);
                    CREATE INDEX snapshots_session ON snapshots(generation);
                """)
                seed = json.dumps(dict(record=dict(session_id="s", run_id="r", activity="idle")))
                db.execute("INSERT INTO snapshots VALUES (2, ?, '[1]')", (seed,))
                db.commit()
                position = bench["index_position"]
                runs = {"peer": dict(session_id="s", run_id="r")}
                with mock.patch.dict(position.__globals__, wait_for=lambda read, children: read()):
                    self.assertIsNone(position(fixture, runs, "idle", stamps={"r": [2]}))
                    self.assertEqual(position(fixture, runs, "idle", stamps={"r": [1]}), (2, 3, None))

    def test_receipt_precedes_queue_and_commit(self):
        event = dict(cursor=8, busy=True, end_us=120_000, queue_us=500, write_us=1_500)
        times = bench["stage_times"](event, 5, "busy", 100, 107)
        self.assertEqual(times, dict(watch=18, hook_to_watch=11, service_queue=.5,
                                     service_write=1.5, service_end=20))
        for invalid in (dict(cursor=5), dict(busy=False), dict(end_us=101_000), dict(queue_us=-1)):
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                bench["stage_times"](event | invalid, 5, "busy", 100, 107)

    def test_same_activity_from_a_previous_cycle_does_not_count_as_publication(self):
        with contextlib.closing(sqlite3.connect(":memory:")) as db:
            db.executescript("""
                CREATE TABLE meta(id INTEGER PRIMARY KEY, generation, ready);
                CREATE TABLE snapshots(generation, source, seed, stamp, PRIMARY KEY(generation,source));
                INSERT INTO meta VALUES (1, 2, 1);
                INSERT INTO snapshots VALUES (1, 'a', '{"record":{"run_id":"r","activity":"busy"}}', '[1]');
                INSERT INTO snapshots VALUES (2, 'a', '{"record":{"run_id":"r","activity":"busy"}}', '[2]');
            """)
            published = bench["certified"]
            self.assertTrue(published(db, "a", "r", "busy", [2]))
            self.assertFalse(published(db, "a", "r", "busy", [1]))
            self.assertFalse(published(db, "a", "s", "busy", [2]))
            self.assertFalse(published(db, "a", "r", "idle", [2]))
            self.assertFalse(published(db, "b", "r", "busy", [2]))
            db.execute("UPDATE meta SET ready=0")
            self.assertFalse(published(db, "a", "r", "busy", [2]))


if __name__ == "__main__":
    unittest.main()
