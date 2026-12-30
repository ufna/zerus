"""A simulated session/1 ledger. No installation or agent process is used."""

from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest
import uuid

import scheduler


TARGETS = ["a" * 32, "b" * 32]
SESSIONS = ["1" * 32, "2" * 32]
WAITING = {"status": "waiting"}
BLOCKED = {"status": "blocked"}


def job(node, add=1, *deps):
    return dict(node=node, add=add, deps=list(deps))


class Schedule(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "checkpoint"
        self.targets = TARGETS
        self.case = dict(nonce=str(uuid.uuid4()), jobs=[job(10)], limit=1)
        self.path.write_text(json.dumps(self.case))
        self.effects = {}
        self.receipts = {}

    def identifier(self, op, key):
        body = json.dumps([op, self.case, key], sort_keys=True, separators=(",", ":"))
        return sha256(body.encode()).hexdigest()

    def port(self, request):
        self.calls += 1
        self.assertLessEqual(self.calls, 4)
        op = request["op"]
        if op == "targets":
            return dict(targets=self.targets)
        if op == "receipt":
            key = request["request"]["id"]
            if key not in self.effects:
                return {"status": "absent"}
            self.assertEqual(self.effects[key], request["request"])
            return self.receipts[key]
        self.assertIn(op, ("start", "send"))
        self.assertFalse(self.issued)
        self.issued = True
        key = request["id"]
        self.assertNotIn(key, self.effects, "A reserved effect was offered twice")
        self.effects[key] = request
        if op == "start":
            answer = dict(session=SESSIONS[self.targets.index(request["target"])])
        else:
            self.assertIn(request["session"], SESSIONS)
            add, a, join, b = request["text"].split()
            self.assertEqual((add, join), ("Add", "and"))
            answer = dict(result=int(a) + int(b))
        self.receipts[key] = dict(status="confirmed", **answer)
        return {"status": "unknown"}

    def step(self, lose=None):
        self.calls, self.issued = 0, False

        def call(request):
            if lose == "before_start" and request["op"] == "start":
                raise EOFError("worker died before admission")
            answer = self.port(request)
            if request["op"] == lose:
                raise TimeoutError("interrupted before consuming the reply")
            return answer

        return scheduler.native_step(self.path, call)

    def finish(self):
        for _ in range(45):
            reply = self.step()
            if reply != WAITING:
                return reply
        self.fail("queue did not settle")

    def test_partial_transfer_uses_first_eligible_job_and_distinct_ids_for_equal_prompts(self):
        self.case.update(jobs=[job(90, 3, 40), job(30, 6, 50), job(40, 4, 10, 20),
                               job(10), job(20), job(50, 6)], limit=3)
        self.path.write_text(json.dumps(self.case))
        expected = dict(status="ready", completed=[dict(node=10, result=1), dict(node=20, result=1),
                                                     dict(node=40, result=6)], remaining=[90, 30, 50])
        self.assertEqual(self.finish(), expected)
        self.assertEqual(self.step(), expected)
        self.assertEqual(list(self.effects.values()), [
            dict(op="start", id=self.identifier("start", 0), target=TARGETS[0]),
            dict(op="send", id=self.identifier("send", 10), session=SESSIONS[0], text="Add 0 and 1"),
            dict(op="start", id=self.identifier("start", 1), target=TARGETS[1]),
            dict(op="send", id=self.identifier("send", 20), session=SESSIONS[1], text="Add 0 and 1"),
            dict(op="send", id=self.identifier("send", 40), session=SESSIONS[0], text="Add 2 and 4")])
        self.assertEqual(json.loads(self.path.read_text()), self.case)

    def test_full_dense_graph_fits_step_and_storage_limits(self):
        self.targets = TARGETS[:1]
        ids = list(range(2**32 - 16, 2**32))
        self.case.update(jobs=[job(n, 9999, *ids[:i]) for i, n in reversed(list(enumerate(ids)))], limit=16)
        self.path.write_text(json.dumps(self.case))
        expected = [dict(node=n, result=9999 * 2**i) for i, n in enumerate(ids)]
        self.assertEqual(self.finish(), dict(status="ready", completed=expected, remaining=[]))
        self.assertEqual(len(self.effects), 17)

    def test_interrupted_before_admission_after_start_and_after_send(self):
        with self.assertRaises(TimeoutError):
            self.step(lose="receipt")
        self.assertFalse(self.effects)
        # The guest saw absent, but its request frame never reached the operator.
        with self.assertRaises(EOFError):
            self.step(lose="before_start")
        self.assertFalse(self.effects)
        with self.assertRaises(TimeoutError):
            self.step(lose="start")
        self.assertEqual(self.step(), WAITING)
        with self.assertRaises(TimeoutError):
            self.step(lose="send")
        with self.assertRaises(TimeoutError):
            self.step(lose="receipt")
        self.assertEqual(self.finish(), dict(status="ready", completed=[dict(node=10, result=1)], remaining=[]))
        self.assertEqual(list(self.effects), [self.identifier("start", 0), self.identifier("send", 10)])

    def test_unsettled_or_lost_receipt_never_allows_the_next_job_or_a_resend(self):
        self.case.update(jobs=[job(10), job(20)], limit=2)
        self.path.write_text(json.dumps(self.case))
        for _ in range(3):
            self.assertEqual(self.step(), WAITING)
        send = self.identifier("send", 10)
        for status in ("unknown", "confirmed", "absent", "refused"):
            self.receipts[send] = dict(status=status)
            self.assertEqual(self.step(), WAITING if status in ("unknown", "confirmed") else BLOCKED)
        self.assertEqual(len(self.effects), 2)

    def test_completed_prefix_is_revalidated_after_restart(self):
        self.case.update(jobs=[job(10), job(20, 1, 10)], limit=2)
        self.path.write_text(json.dumps(self.case))
        for _ in range(4):
            self.assertEqual(self.step(), WAITING)
        journal = self.path.with_suffix(".receipts")
        original = journal.read_text()
        for field in ("request", "answer"):
            saved = json.loads(original)
            request, answer = saved["done"][-1]
            if field == "request":
                request["text"] = "Add 1 and 2"
            else:
                answer["result"] = True
            journal.write_text(json.dumps(saved))
            self.assertEqual(self.step(), BLOCKED)
        self.assertEqual(len(self.effects), 2)

    def test_wrong_untyped_or_oversized_results_cannot_unlock_a_dependent(self):
        self.case.update(jobs=[job(10), job(20, 1, 10)], limit=2)
        self.path.write_text(json.dumps(self.case))
        for _ in range(3):
            self.assertEqual(self.step(), WAITING)
        for result in (True, 1.0, "1", 0, 2, -1, 2**32, None):
            with self.subTest(result=result):
                self.receipts[self.identifier("send", 10)] = dict(status="confirmed", result=result)
                self.assertEqual(self.step(), BLOCKED)
        self.assertEqual(len(self.effects), 2)

    def test_changed_approval_or_checkpoint_blocks(self):
        for targets in ([], [TARGETS[0]] * 2, TARGETS + ["c" * 32], ["a"], [None]):
            self.targets = targets
            self.assertEqual(self.step(), BLOCKED)
        self.targets = TARGETS
        self.assertEqual(self.step(), WAITING)
        self.targets = TARGETS[::-1]
        self.assertEqual(self.step(), BLOCKED)
        self.targets = TARGETS
        self.path.write_text(json.dumps(dict(self.case, nonce=str(uuid.uuid4()))))
        self.assertEqual(self.step(), BLOCKED)
        self.assertEqual(len(self.effects), 1)

    def test_reject_malformed_or_cyclic_suffix_before_any_port_call(self):
        cases = [dict(nonce="00000000-0000-1000-8000-000000000001"), dict(nonce=uuid.uuid4().hex),
                 dict(limit=0), dict(limit=2), dict(limit=True), dict(extra=0)]
        for jobs in ([], [job(i + 1) for i in range(17)], [job(1), job(1)],
                     [job(1), job(2, 1, 3), job(3, 1, 2)], [job(1), job(2, 1, 3)],
                     [job(0)], [job(2**32)], [job(True)], [job(1, True)], [job(1, 0)],
                     [job(1, 10000)], [job(1, 2, 1)], [job(1), job(2, 1, 1, 1)],
                     [job(1), job(2, 1, True)], [dict(job(1), other=1)]):
            cases.append(dict(jobs=jobs))
        raw = json.dumps(self.case)
        for text in [json.dumps(dict(self.case, **c)) for c in cases] + [
                '{"limit":1,' + raw[1:], " " * 4096 + raw, "[]", "{"]:
            with self.subTest(text=text[:96]):
                self.path.write_text(text)
                self.assertEqual(scheduler.native_step(self.path, self.fail), BLOCKED)


if __name__ == "__main__":
    unittest.main()
