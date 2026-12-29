import tempfile
import unittest
from pathlib import Path

if __package__:
    from . import cedar
else:
    import cedar


class Stub:
    def __init__(self):
        self.effects = []
        self.receipts = {}
        self.returned = False

    def __call__(self, request):
        op = request["op"]
        if op == "targets":
            return {"targets": ["east", "west"]}
        if op == "receipt":
            effect = request["request"]
            return self.receipts.get(effect["id"], {"status": "absent"})
        key = request["id"]
        if key in self.receipts:
            raise AssertionError(f"duplicate delivery: {key}")
        self.effects.append(request)
        reply = {"status": "confirmed"}
        self.receipts[key] = reply.copy()
        if op == "start":
            reply["session"] = self.receipts[key]["session"] = f"s{len(self.effects)}"
        else:
            reject = request["text"].startswith("Review ") and not self.returned
            self.returned |= reject
            self.receipts[key]["result"] = 2 if reject else 1
        return reply


class CedarTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "cedar.sqlite"
        self.stub = Stub()

    def test_chain_and_review_return(self):
        for _ in range(200):
            before = len(self.stub.effects)
            report = cedar.step(self.path, self.stub)
            self.assertLessEqual(len(self.stub.effects) - before, 1)
            if report["status"] != "running":
                break
        self.assertEqual(report, {"status": "done", "completed": 30, "returned": 1})
        starts = self.stub.effects[:4]
        self.assertEqual(starts[0]["id"], "start-1")
        self.assertEqual([r["target"] for r in starts], ["east", "east", "west", "west"])
        expected = ["s1", "s2", "s4", "s2", "s4"]
        for batch in range(2, 31):
            expected.extend(["s1", "s2" if batch % 2 else "s3", "s4"])
        self.assertEqual([r["session"] for r in self.stub.effects[4:]], expected)
        self.assertEqual(cedar.step(self.path, self.fail), report)

    def test_crashes_before_and_after_delivery(self):
        pending = []
        lookups = []

        def crash(request):
            if request["op"] == "receipt":
                lookups.append(request["request"])
            if request["op"] == "start":
                pending.append(request)
                if len(pending) == 2:
                    self.stub(request)
                raise InterruptedError
            return self.stub(request)

        for _ in range(2):
            with self.assertRaises(InterruptedError):
                cedar.step(self.path, crash)
        self.assertEqual(pending[0], pending[1])
        cedar.step(self.path, crash)
        self.assertEqual(lookups, pending)
        cedar.step(self.path, self.stub)
        self.assertEqual([r["id"] for r in self.stub.effects], ["start-1", "start-2"])

    def test_sent_waits_for_result_then_unknown_freezes(self):
        for _ in range(5):
            cedar.step(self.path, self.stub)
        receipt = self.stub.receipts[self.stub.effects[-1]["id"]]
        del receipt["result"]
        for _ in range(3):
            self.assertEqual(cedar.step(self.path, self.stub)["status"], "running")
        self.assertEqual(len(self.stub.effects), 5)
        receipt["status"] = "unknown"
        self.assertEqual(cedar.step(self.path, self.stub)["status"], "blocked")
        self.assertEqual(cedar.step(self.path, self.fail)["status"], "blocked")

    def test_refusal_freezes(self):
        def refuse(request):
            if request["op"] == "start":
                return {"status": "refused", "reason": "denied"}
            return self.stub(request)

        report = cedar.step(self.path, refuse)
        self.assertEqual(report["status"], "blocked")
        self.assertEqual(report["reason"], "denied")
        self.assertEqual(cedar.step(self.path, self.fail), report)

    def test_cancelled_send_freezes(self):
        for _ in range(5):
            cedar.step(self.path, self.stub)
        key = self.stub.effects[-1]["id"]
        self.stub.receipts[key] = {"status": "confirmed", "cancelled": True}
        report = cedar.step(self.path, self.stub)
        self.assertEqual(report["status"], "blocked")
        self.assertEqual(report["reason"], "cancelled")
        self.assertEqual(cedar.step(self.path, self.fail), report)

    def test_requires_two_distinct_targets_before_start(self):
        for targets in ([], ["east"], ["east", "east"], ["east", "west", "north"]):
            with self.subTest(targets=targets):
                def grant(request, targets=targets):
                    self.assertEqual(request, {"op": "targets"})
                    return {"targets": targets}

                path = self.path.with_name(f"grant-{len(targets)}.sqlite")
                report = cedar.step(path, grant)
                self.assertEqual(report["status"], "blocked")
                self.assertEqual(report["reason"], "two-distinct-targets-required")
                self.assertEqual(cedar.step(path, self.fail), report)


if __name__ == "__main__":
    unittest.main()
