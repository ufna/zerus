import tempfile
import unittest
from pathlib import Path

if __package__:
    from .tide import step
else:
    from tide import step


class TideTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.path = Path(scratch.name) / "state"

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

    def test_uncertain_or_refused_request_stays_blocked(self):
        for response in ({"status": "unknown"}, {"status": "refused", "reason": "denied"}):
            path = self.path.with_name(response["status"])
            replies = iter([{"targets": ["east", "west"]}, {"status": "absent"}, response])
            self.assertEqual(step(path, lambda _: next(replies))["status"], "blocked")
            self.assertEqual(step(path, self.fail)["status"], "blocked")


if __name__ == "__main__":
    unittest.main()
