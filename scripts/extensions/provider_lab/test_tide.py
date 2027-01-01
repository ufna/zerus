import json
import tempfile
import unittest
from pathlib import Path

if __package__:
    from .tide import API, groups, native_step, outcome, step, view
else:
    from tide import API, groups, native_step, outcome, step, view


class TideTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.path = Path(scratch.name) / "state"

    def test_groups_keep_confirmed_probes_without_opening_a_panel(self):
        self.assertEqual(API["groups"], 1)
        self.assertEqual(groups(self.path, {}), {"groups": []})
        self.assertEqual(list(self.path.parent.iterdir()), [])
        replies = iter([
            {"targets": ["1" * 32, "2" * 32]}, {"status": "absent"}, {"status": "unknown"},
            {"status": "confirmed", "session": "a" * 32},
            {"status": "confirmed", "result": 271},
            {"status": "confirmed", "session": "b" * 32},
            {"status": "confirmed", "result": 0},
        ])
        west = {"handle": "a" * 32, "label": "West", "primary": False}
        east = {"handle": "b" * 32, "label": "East", "primary": False}
        for members in ([], [west], [west], [west, east], [west, east]):
            native_step(self.path, lambda _: next(replies))
            before = self.path.read_bytes()
            group = {"id": "main", "label": "Tide probes", "members": members}
            self.assertEqual(groups(self.path, {}), {"groups": [group] if members else []})
            self.assertEqual(self.path.read_bytes(), before)
            self.assertEqual(list(self.path.parent.iterdir()), [self.path])

    def test_notices_report_only_completed_degraded_probes(self):
        self.assertEqual(API["notices"], 1)
        event = {"features": ["notices/1"]}
        self.assertEqual(groups(self.path, event), {"groups": [], "notices": []})
        self.assertFalse(self.path.exists())
        replies = iter([
            {"targets": ["1" * 32, "2" * 32]}, {"status": "confirmed", "session": "a" * 32},
            {"status": "confirmed", "result": 270},
            {"status": "confirmed", "session": "b" * 32},
            {"status": "confirmed", "result": 0},
        ])
        degraded = ["West probe is degraded"]
        for expected in ([], degraded, degraded, degraded):
            native_step(self.path, lambda _: next(replies))
            before = self.path.read_bytes()
            legacy = groups(self.path, {})
            self.assertNotIn("notices", legacy)
            self.assertEqual(groups(self.path, event), dict(legacy, notices=expected))
            self.assertEqual(self.path.read_bytes(), before)
            self.assertEqual(list(self.path.parent.iterdir()), [self.path])

    def test_no_absence_proof_from_a_missing_panel(self):
        view(self.path, {"surface": "page"})
        panel = self.path.with_suffix(".panel")
        panel.unlink()
        self.assertEqual(outcome(self.path, {"request": "f" * 32}), {"status": "unknown"})
        with self.assertRaisesRegex(ValueError, "Missing panel history"):
            view(self.path, {"surface": "page"})
        self.assertEqual(outcome(self.path, {"request": "f" * 32}), {"status": "unknown"})
        self.assertFalse(panel.exists())

    def test_lost_returns_and_delayed_results(self):
        receipts = {}
        sent = {}

        def call(request):
            op = request["op"]
            if op == "targets":
                return {"targets": ["east", "west"]}
            if op == "receipt":
                effect = request["request"]
                key = effect["id"]
                if key in sent:
                    self.assertEqual(effect, sent[key])
                return receipts.get(key, {"status": "absent"})
            key = request["id"]
            self.assertNotIn(key, receipts)
            sent[key] = request.copy()
            receipts[key] = {"status": "confirmed"}
            if op == "start":
                receipts[key]["session"] = "session/" + request["target"]
            else:
                self.assertEqual(op, "send")
                expected = {"probe-1": "session/east", "probe-2": "session/west"}
                self.assertEqual(request["session"], expected[key])
            if key in ("start-1", "probe-1"):
                raise ConnectionError("lost return")
            return receipts[key]

        with self.assertRaises(ConnectionError):
            step(self.path, call)
        self.assertEqual(step(self.path, call)["completed"], 0)
        with self.assertRaises(ConnectionError):
            step(self.path, call)
        self.assertEqual(step(self.path, call)["completed"], 0)
        receipts["probe-1"]["result"] = 1
        for _ in range(3):  # collect east, start west, send west
            self.assertEqual(step(self.path, call)["completed"], 1)
        receipts["probe-2"]["result"] = 2
        done = {"status": "done", "completed": 2, "healthy": 1}
        self.assertEqual(step(self.path, call), done)
        self.assertEqual(step(self.path, self.fail), done)

    def test_cancelled_send_stops_polling(self):
        replies = iter([
            {"targets": ["east", "west"]},
            {"status": "confirmed", "session": "session/east"},
            {"status": "absent"},
            {"status": "confirmed"},
            {"status": "confirmed", "cancelled": True},
        ])

        def call(_):
            return next(replies)

        self.assertEqual(step(self.path, call)["status"], "running")
        self.assertEqual(step(self.path, call)["status"], "running")
        blocked = {"status": "blocked", "reason": "cancelled", "completed": 0, "healthy": 0}
        self.assertEqual(step(self.path, call), blocked)
        self.assertEqual(step(self.path, self.fail), blocked)

    def test_refused_request_stays_blocked(self):
        replies = iter([{"targets": ["east", "west"]}, {"status": "absent"},
                        {"status": "refused", "reason": "denied"}])
        report = step(self.path, lambda _: next(replies))
        self.assertEqual((report["status"], report["reason"]), ("blocked", "denied"))
        self.assertEqual(step(self.path, self.fail), report)

    def test_unknown_recovers_with_the_same_receipt(self):
        for run in (step, native_step):
            with self.subTest(run=run):
                path = self.path.with_name(run.__name__)
                log = []
                replies = iter([
                    {"targets": ["east", "west"]}, {"status": "unknown"},
                    {"status": "absent"}, {"status": "unknown"},
                    {"status": "unknown"}, {"status": "confirmed", "session": "a" * 32},
                    {"status": "absent"}, {"status": "unknown"},
                    {"status": "confirmed"}, {"status": "confirmed", "result": None},
                    {"status": "confirmed", "result": 271 if run is native_step else 1},
                ])

                def call(request):
                    log.append(request)
                    return next(replies)

                for _ in range(7):
                    self.assertEqual(run(path, call)["status"], "running")
                report = run(path, call)
                self.assertEqual((report["completed"], report["healthy"]), (1, 1))
                self.assertEqual([r["op"] for r in log if r["op"] != "receipt"],
                                 ["targets", "start", "send"])
                for effect in (log[3], log[7]):
                    self.assertEqual(log.count({"op": "receipt", "request": effect}), 4)

    def test_unknown_then_absent_is_not_authority_to_replay(self):
        replies = iter([{"targets": ["east", "west"]}, {"status": "absent"},
                        {"status": "unknown"}, {"status": "absent"}])
        self.assertEqual(step(self.path, lambda _: next(replies))["status"], "running")
        report = step(self.path, lambda _: next(replies))
        self.assertEqual(report["reason"], "missing-receipt")
        self.assertEqual(step(self.path, self.fail), report)

    def test_synthetic_gauges_keep_real_answers_including_zero(self):
        for value, healthy in ((271, 2), (1, 1), (0xffffffff, 1)):
            path = self.path.with_name(str(value))
            log = []

            def call(request):
                if request["op"] == "targets":
                    return {"targets": ["west", "east"]}
                if request["op"] == "receipt":
                    return {"status": "absent"}
                if request["op"] == "start":
                    return {"status": "confirmed", "session": "session/" + request["target"]}
                self.assertEqual(request["op"], "send")
                log.append(request)
                self.assertLessEqual(len(request["text"].encode()), 256)
                self.assertIn("Do not inspect the machine or edit files.", request["text"])
                return {"status": "confirmed", "result": value if len(log) == 1 else 0}

            for _ in range(4):
                report = native_step(path, call)
            self.assertEqual([r["session"] for r in log], ["session/west", "session/east"])
            self.assertIn("Compute 173 + 98.", log[0]["text"])
            self.assertIn("Compute 90 - 90.", log[1]["text"])
            self.assertEqual(report, {"status": "done", "completed": 2, "healthy": healthy})
            self.assertEqual(native_step(path, self.fail), report)
            self.assertEqual(json.loads(path.read_bytes())["answers"], [value, 0])
            self.assertEqual(view(path, {"surface": "page"})["title"], "Synthetic gauges")
            with self.assertRaises(ValueError):
                step(path, self.fail)

    def test_native_rejects_malformed_results(self):
        for value in (True, 271.0, "271", -1, 0x100000000):
            path = self.path.with_name(repr(value))
            replies = iter([{"targets": ["west", "east"]}, {"status": "confirmed", "session": "a"},
                            {"status": "confirmed", "result": value}])
            native_step(path, lambda _: next(replies))
            report = native_step(path, lambda _: next(replies))
            self.assertEqual(report["reason"], "invalid-result")
            self.assertEqual(native_step(path, self.fail), report)


if __name__ == "__main__":
    unittest.main()
