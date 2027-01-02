import contextlib
import json
from pathlib import Path
import runpy
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch


bench = runpy.run_path(str(Path(__file__).with_name("session-start.py")))


class SessionStart(unittest.TestCase):
    def test_existing_turn_waits_for_both_commits_on_the_original_run(self):
        turn = bench["background_turn"]
        fixture = Mock()
        fixture.binding.return_value = {"run_id": "old"}
        history = []
        fixture.t.side_effect = lambda *args: history.append(args[-2])

        def row(activity, run="old"):
            return (1, json.dumps(dict(name="codex/p/anchor", run_id=run, activity=activity)), 1)

        def observe(db, key):
            self.assertEqual(key, "run:old")
            history.append("read")
            return next(states)

        states = iter([row("idle"), row("idle"), row("busy"), row("busy"), row("idle")])
        with patch.dict(turn.__globals__, catalog_row=observe):
            turn(fixture, None, [])
            self.assertEqual(history, ["read", "busy", "read", "read", "idle", "read", "read"])
            states = iter([row("idle"), row("busy", run="different")])
            with self.assertRaisesRegex(RuntimeError, "identity"):
                turn(fixture, None, [])

    def test_only_absent_timing_is_optional(self):
        observe = bench["service_observation"]
        reports = Mock()
        reports.get.side_effect = bench["Empty"]
        with self.assertRaisesRegex(RuntimeError, "Missing Watch launch delta"):
            observe(reports, 1, 0, False)
        self.assertEqual(observe(reports, 1, 0, True), {"missing_watch_delta": True})
        reports.get.side_effect = None
        reports.get.return_value = dict(queue_us=1, write_us=1, end_us=4000, launch=1)
        with self.assertRaisesRegex(RuntimeError, "Unexpected launch delta"):
            observe(reports, 1, 0, True)

    def test_only_the_initial_agent_event_waits(self):
        delay = bench["delay_first_event"]
        script = 'event("SessionStart")\nfor line in sys.stdin:\n    event("SessionStart")\n'
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "boot-delay-ms").write_text("250")
            observed = []
            from types import SimpleNamespace
            exec(delay(script), dict(home=root, sys=SimpleNamespace(stdin=["again"]),
                                     time=SimpleNamespace(sleep=observed.append), event=observed.append))
            self.assertEqual(observed, [0.25, "SessionStart", "SessionStart"])
        for invalid in ("", script + script):
            with self.assertRaises(RuntimeError):
                delay(invalid)

    def test_journal_hint_matches_only_the_new_session(self):
        hint = bench["journal_hint"]
        with contextlib.closing(sqlite3.connect(":memory:")) as db:
            db.executescript("""
                CREATE TABLE events(seq INTEGER PRIMARY KEY, name TEXT, conversation TEXT);
                CREATE INDEX events_session ON events(name, conversation, seq);
                INSERT INTO events VALUES(1, 'launch', 'session:launch'),
                                         (2, 'session:launch2', 'other');
            """)
            self.assertFalse(hint(db, "launch"))
            db.execute("INSERT INTO events VALUES(3, 'session:launch', 'other')")
            self.assertTrue(hint(db, "launch"))

    def test_cold_layout_only_resets_disposable_ranks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "fixture"
            base = root / ("Library/Application Support" if sys.platform == "darwin" else ".local/share")
            path = base / "dev.zerus.next" / "organization-layout.json"
            path.parent.mkdir(parents=True)
            draft = path.with_name("draft.json")
            draft.write_text("draft")
            path.write_text("layout")
            self.assertEqual(bench["cold_layout"](root), 1)
            self.assertEqual(bench["cold_layout"](root), 0)
            self.assertEqual(draft.read_text(), "draft")
            (base / "com.hgdev.hgs-tray").symlink_to(tmp, target_is_directory=True)
            external = Path(tmp) / path.name
            external.write_text("outside")
            with self.assertRaises(RuntimeError):
                bench["cold_layout"](root)
            self.assertTrue(external.exists())

    def test_launch_window_excludes_ordinary_pages_and_filter_requests(self):
        receive = bench["native_neighbours"]
        counts = dict(available=24, requested=True, searched=True, rows=17)
        self.assertEqual(receive(counts)["rows"], 17)
        self.assertIsNone(receive(dict(counts, searched=False, rows=128))["rows"])
        self.assertIsNone(receive(dict(counts, requested=False, rows=48))["rows"])
        for invalid in [{}, dict(counts, rows=25), dict(counts, available=25),
                        dict(counts, searched=1), dict(counts, rows=-1)]:
            with self.assertRaises(RuntimeError):
                receive(invalid)

    def test_visible_neighbours_require_consistent_counts_and_exclude_identities(self):
        receive = bench["visible_neighbours"]
        counts = dict(frames=10, missing=1, changed=3, entered=12, otherProject=4, moved=1)
        self.assertEqual(receive(dict(counts, extra="ignored")), counts)
        measured = dict(counts, held=3, loading=8)
        self.assertEqual(receive(measured), measured)
        for invalid in [dict(measured, held=9), dict(measured, loading=11), dict(counts, held=1),
                        None, {}, dict(counts, frames=True), dict(counts, moved=-1),
                        dict(counts, changed=10), dict(counts, missing=10),
                        dict(counts, changed=0), dict(counts, otherProject=13)]:
            with self.assertRaises(RuntimeError):
                receive(invalid)

    def test_control_and_candidate_each_follow_both_presence_conditions(self):
        order = [bench["control_turn"](i) for i in range(16)]
        for offset in range(0, 16, 4):
            block = order[offset:offset + 4]
            self.assertEqual(sum(block[::2]), 1)
            self.assertEqual(sum(block[1::2]), 1)

    def test_watch_arrival_excludes_the_service_queue_and_write(self):
        sample = dict(launch=2, end_us=1014250, write_us=3500, queue_us=750)
        times = bench["service_times"]
        self.assertEqual(times(sample, 1000, 2),
                         dict(watch=10, service_queue=.75, service_write=3.5, service_end=14.2))
        for invalid in [dict(sample, launch=1), dict(sample, write_us=-1), dict(sample, end_us=1003000)]:
            with self.assertRaises(RuntimeError):
                times(invalid, 1000, 2)

    def test_only_a_complete_prior_roster_can_release_a_ready_launch(self):
        signal = bench["window_signal"]
        started = dict(started=True, rows=2, at=1000)
        ready = dict(complete=1840, ready=1900, rows=8, totals={"batches": 3})
        self.assertTrue(signal(started, {}, "opening", 9))
        self.assertTrue(signal(started, {}, "arrival", 9))
        self.assertTrue(signal({"started": True}, {}, "delay", 9))
        for state in ("ready", "opening", "arrival"):
            with self.assertRaises(RuntimeError):
                signal({"started": True}, {}, state, 9)
        result = {}
        self.assertFalse(signal(started, result, "ready", 9))
        for invalid in [dict(ready, rows=7), dict(ready, rows=9), dict(ready, ready=1700), dict(ready, complete=999)]:
            with self.assertRaises(RuntimeError):
                signal(invalid, result, "ready", 9)
        self.assertTrue(signal(ready, result, "ready", 9))
        self.assertEqual((result["catalog_ms"], result["ready_ms"], result["initial_rows"]), (840, 900, 2))
        self.assertEqual(result["to_ready"], {"batches": 3})

    def test_early_hit_needs_a_full_roster_and_keeps_the_first_hit(self):
        receive = bench["window_frame"]
        event = dict(status="idle", selected=True, arrival=dict(at=1100, rows=4),
                     selectedAt=1101, applied=1101, first=1130, full=False, rows=6, badgeY=362,
                     mounted=0, below=4.5,
                     totals={"rows": 6, "applyMs": 10})
        result = {}
        receive(event, result, "arrival", 10, 1000)
        self.assertNotIn("full_frame", result)
        self.assertEqual((result["frame"], result["frame_rows"], result["roster_wait_ms"]), (130, 6, 1))
        final = dict(event, full=True, rows=10, applied=1180, first=1200, badgeY=363,
                     mounted=12, below=300,
                     totals={"rows": 10, "applyMs": 25})
        receive(final, result, "arrival", 10, 1000)
        self.assertEqual((result["frame"], result["full_frame"], result["frame_rows"]), (130, 200, 6))
        self.assertEqual((result["badge_y"], result["full_badge_y"]), (362, 363))
        self.assertEqual((result["mounted"], result["below_px"], result["full_below_px"]), (12, 4.5, 300))
        self.assertEqual(result["to_frame"], event["totals"])
        self.assertEqual(result["to_full"], final["totals"])
        with self.assertRaises(RuntimeError):
            receive(event, result, "arrival", 10, 1000)
        with self.assertRaises(RuntimeError):
            receive(event, {}, "opening", 10, 1000)
        for invalid in [dict(final, selected=False), dict(final, rows=9), dict(event, full=True),
                        dict(event, selectedAt=1080), dict(event, status="missing"), dict(event, below=-4),
                        dict(event, mounted=True), dict(event, below=float("nan"))]:
            with self.assertRaises(RuntimeError):
                receive(invalid, {}, "arrival", 10, 1000)

    def test_native_arrival_separates_walk_and_pull_without_requiring_a_journal(self):
        read = bench["native_arrival"]
        record = dict(pages=79, advanced=1120, baseline=1410, journal=1422, push=1425, pull=1450)
        measured = read(dict(record, checks=2, prefix=3), 1000)
        self.assertEqual((measured["checks"], measured["prefix"]), (2, 3))
        for checks, prefix in [(0, 1), (3, 0), (1, 129), (True, 1), (1, None)]:
            with self.assertRaises(RuntimeError):
                read(dict(record, checks=checks, prefix=prefix), 1000)
        self.assertEqual(read(record, 1000), dict(pages=79, advanced=120, baseline=410, journal=422,
                                                 push=425, pull=450))
        self.assertEqual(read(dict(pages=1, push=1030, pull=1035), 1000),
                         dict(pages=1, push=30, pull=35))
        for bad in [dict(pages=-1), dict(push=1460), dict(push=950), dict(journal=1450), dict(pull=None)]:
            with self.assertRaises(RuntimeError):
                read(record | bad, 1000)

    def test_first_hit_can_already_have_the_complete_roster(self):
        result = {}
        event = dict(status="idle", selected=True, arrival=dict(at=1110, rows=10),
                     selectedAt=1110, applied=1110, first=1130, full=True, rows=10)
        bench["window_frame"](event, result, "arrival", 10, 1000)
        self.assertEqual(result["frame"], result["full_frame"])

    def test_only_a_matched_batch_has_transport_timing(self):
        event = {"first": 1270, "frame": 1290, "applied": 1240}
        self.assertEqual(bench["frame_times"](event, 1000), {"frame": 270, "applied": 240})
        event["batch"] = {"received": 1190, "decoded": 1193, "applying": 1210}
        self.assertEqual(bench["frame_times"](event, 1000),
                         dict(frame=270, applied=240, received=190, decoded=193, applying=210))
        batch = dict(event["batch"], rows=73, ms=41)
        self.assertEqual(bench["frame_times"](dict(event, batch=batch), 1000),
                         dict(frame=270, applied=240, received=190, decoded=193, applying=210,
                              batch_rows=73, batch_ms=41))
        for invalid in [dict(batch, rows=0), dict(batch, ms=True), dict(batch, ms=-1),
                        dict(event["batch"], rows=73)]:
            with self.assertRaises(RuntimeError):
                bench["frame_times"](dict(event, batch=invalid), 1000)

    def test_arrival_before_the_complete_roster_is_not_selection_time(self):
        event = dict(first=1780, frame=1800, applied=1700, rows=10002, arrival=dict(at=1250, rows=256))
        times = bench["frame_times"](event, 1000)
        self.assertEqual(times, dict(frame=780, applied=700, arrival_ms=250, arrival_rows=256, roster_wait_ms=450))
        for at, rows in [(999, 256), (1701, 256), (1250, 0), (1250, 10003)]:
            with self.assertRaisesRegex(RuntimeError, "Unexpected launch arrival"):
                bench["frame_times"](dict(event, arrival=dict(at=at, rows=rows)), 1000)

    def test_only_the_visible_local_generation_can_confirm_a_launch(self):
        seen = {"run:one": "codex/p/one", "run:two": "codex/p/two"}
        with contextlib.closing(sqlite3.connect(":memory:")) as db:
            db.executescript("""
                CREATE TABLE desktop_catalog_sources(computer TEXT,visible INTEGER,complete INTEGER,generation INTEGER);
                CREATE TABLE desktop_catalog_generations(id INTEGER,rows INTEGER);
                CREATE TABLE desktop_catalog_rows(generation INTEGER,key TEXT,json TEXT);
                INSERT INTO desktop_catalog_sources VALUES('',1,1,7),('peer',3,1,1);
                INSERT INTO desktop_catalog_generations VALUES(1,2),(2,2),(3,2);
            """)
            for generation in (1, 2, 3):
                db.executemany("INSERT INTO desktop_catalog_rows VALUES(?,?,?)",
                               [(generation, key, json.dumps(dict(name=name))) for key, name in seen.items()])
            bench["check_visible"](db, {})
            bench["check_visible"](db, seen)
            self.assertEqual(bench["catalog_row"](db, "run:one")[0], 2)
            self.assertEqual(bench["source"](db), (7, 1))
            db.execute("UPDATE desktop_catalog_sources SET generation=8,complete=0 WHERE computer=''")
            self.assertEqual(bench["source"](db), (8, 0))
            self.assertIsNone(bench["catalog_row"](db, "run:one"))
            bench["check_visible"](db, seen)
            db.execute("UPDATE desktop_catalog_sources SET visible=2,complete=1 WHERE computer=''")
            bench["check_visible"](db, seen)
            db.execute("DELETE FROM desktop_catalog_rows WHERE generation=2 AND key='run:one'")
            with self.assertRaisesRegex(RuntimeError, "missing=1, renamed=0"):
                bench["check_visible"](db, seen)
            db.execute("INSERT INTO desktop_catalog_rows VALUES(2,'run:one',?)",
                       (json.dumps(dict(name="codex/p/other")),))
            with self.assertRaisesRegex(RuntimeError, "missing=0, renamed=1"):
                bench["check_visible"](db, seen)
