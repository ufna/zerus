import contextlib
import json
from pathlib import Path
import runpy
import sqlite3
import unittest


bench = runpy.run_path(str(Path(__file__).with_name("session-start.py")))


class SessionStart(unittest.TestCase):
    def test_only_a_complete_prior_roster_can_release_a_ready_launch(self):
        signal = bench["window_signal"]
        started = dict(started=True, rows=2, at=1000)
        ready = dict(complete=1840, ready=1900, rows=8, totals={"batches": 3})
        self.assertTrue(signal(started, {}, "opening", 9))
        self.assertTrue(signal({"started": True}, {}, "delay", 9))
        for state in ("ready", "opening"):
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

    def test_only_a_matched_batch_has_transport_timing(self):
        event = {"first": 1270, "frame": 1290, "applied": 1240}
        self.assertEqual(bench["frame_times"](event, 1000), {"frame": 270, "applied": 240})
        event["batch"] = {"received": 1190, "decoded": 1193, "applying": 1210}
        self.assertEqual(bench["frame_times"](event, 1000),
                         dict(frame=270, applied=240, received=190, decoded=193, applying=210))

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
