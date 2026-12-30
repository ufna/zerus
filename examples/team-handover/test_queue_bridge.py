"""Use the real operator, scheduler and verifier with two simulated session owners."""

from contextlib import closing
from copy import deepcopy
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

from test_queue_proof import Fixture, uid

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import queue_bridge as queue


isolated = unittest.skipUnless(sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1",
                               "requires opt-in Linux Bubblewrap with ZERUS_LAB_BWRAP=1")


class QueueTransfer(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name) / "transfer"
        self.cli = self.root.parent / "unused-cli"
        self.origins, self.answers, self.approvals = {}, {}, {}
        self.sends, self.revocations = [], []
        self.interrupt_revoke = self.lose_last_send = False
        self.enterContext(patch.object(queue.Host, "_run", side_effect=AssertionError("unexpected CLI")))
        self.transport = self.enterContext(patch.object(queue.Host, "_call", side_effect=self.owner))
        self.targets = [dict(machine=uid(), slots=[dict(agent="codex", folder="/tmp")]) for _ in range(2)]
        team = dict(id=uid(), project="example", home=uid(), status="paused", revision=7)
        self.hold = dict(transfer=uid(), revision=7, program=queue.digest(queue.PROGRAM.read_bytes()), items=[])
        self.snapshot = dict(team=team, team_id=team["id"], project=team["project"], tasks=[])
        # Two identical prompts get separate receipts. The third uses both results.
        for node, value, deps in ((30, 4, [10, 20]), (40, 6, [50]), (10, 1, []), (20, 1, []), (50, 2, [30])):
            task = dict(project=team["project"], uuid=uid())
            history = queue.digest(str(node).encode())
            self.hold["items"].append(dict(node=node, deps=deps, task=task, history_revision=history))
            self.snapshot["tasks"].append(dict(task, history_revision=history, stage="todo",
                team=dict(team=team["id"], home=team["home"]), title=f"Add {value}", writable=True,
                text="Add this value to the results of its dependencies.", log=["private history"]))
        self.approval = queue.stage(self.root, self.hold, self.snapshot, self.targets, int(time.time()) + 600, 3)
        self.transport.assert_not_called()

    def owner(self, machine, args, data=None, *, plain=False):
        if args[:2] == ["delivery", "receipt"]:
            lookup = {k.removeprefix("expected_"): v for k, v in json.loads(data).items()}
            return dict(lookup, name=args[2], status="unknown")
        if args[:2] == ["extension", "provider"]:
            op = args[2]
            body = json.loads(data) if data else {}
            if op == "authorize":
                self.approvals[machine] = (body["limit"], body["per_hour"])
            elif op == "send":
                prompt = json.loads(body["wire"])["text"].splitlines()[0]
                add, left, join, right = prompt.split()
                self.assertEqual((add, join), ("Add", "and"))
                self.assertNotIn(body["request"], self.answers)
                self.sends.append((machine, prompt, body["request"]))
                self.answers[body["request"]] = int(left) + int(right)
                if self.lose_last_send and len(self.sends) == 3:
                    raise TimeoutError("lost delivery receipt")
            elif op == "action":
                return {"status": "unknown"}
            elif op == "receipt":
                self.answer = self.answers[body["request"]]
            elif op == "revoke":
                self.revocations.append(machine)
                if self.interrupt_revoke and machine == self.targets[0]["machine"]:
                    self.interrupt_revoke = False
                    raise TimeoutError("owner lost contact during closure")
        return Fixture._call(self, machine, args, data, plain=plain)

    def operator(self):
        return closing(queue.Host(self.root / "operator", cli=self.cli))

    def activate(self):
        queue.activate(self.root, self.cli, self.hold, self.snapshot, self.approval)

    def step(self):
        return queue.step(self.root, self.cli, self.hold, self.snapshot)

    def finish(self):
        for _ in range(32):
            release = self.step()
            if release is not None:
                return release
        self.fail("queue did not settle")

    def changed_source(self):
        yield dict(self.hold, transfer=uid()), self.snapshot
        changed = deepcopy(self.snapshot)
        changed["tasks"][0]["log"].append("late edit")
        yield self.hold, changed
        changed = deepcopy(self.snapshot)
        changed["tasks"][0]["writable"] = 1  # True == 1 in Python, distinct on the wire.
        yield self.hold, changed

    def test_interrupted_schema_creation_proves_no_owner_was_contacted(self):
        with patch("scripts.extensions.provider_lab.session_host._open", side_effect=InterruptedError):
            with self.assertRaises(InterruptedError):
                self.activate()
        db = self.root / "operator" / "operator.db"
        self.assertEqual(db.read_bytes(), b"")
        self.assertTrue((self.root / "preparing").exists())
        self.assertFalse((self.root / "activated").exists())
        discard = queue.abandon(self.root, self.cli)
        self.assertEqual(discard["results"], [])
        self.assertEqual(discard, queue.abandon(self.root, self.cli))
        self.assertTrue(db.exists())
        with self.assertRaises(ValueError):
            self.activate()
        self.transport.assert_not_called()

    def test_missing_database_after_activation_does_not_prove_a_discard(self):
        with patch.object(queue.Host, "enroll", side_effect=InterruptedError):
            with self.assertRaises(InterruptedError):
                self.activate()
        self.assertFalse((self.root / "preparing").exists())
        self.assertTrue((self.root / "activated").exists())
        self.transport.assert_not_called()
        directory = self.root / "operator"
        lost = self.root / "saved"
        directory.rename(lost)
        with self.assertRaisesRegex(ValueError, "Lost operator journal"):
            queue.abandon(self.root, self.cli)
        self.assertFalse((self.root / "cancelled").exists())
        lost.rename(directory)
        self.assertEqual(queue.abandon(self.root, self.cli)["results"], [])
        self.transport.assert_not_called()

    def test_approval_pins_the_source_exercise_and_budget_before_contact(self):
        for hold, snapshot in self.changed_source():
            with self.assertRaises(ValueError):
                queue.activate(self.root, self.cli, hold, snapshot, self.approval)
        path = self.root / "draft"
        draft = queue.read(path)
        for field in ("case", "review"):
            altered = deepcopy(draft)
            if field == "case":
                altered["case"]["jobs"][0]["add"] += 1
            else:
                altered["review"]["limit"] += 1
            path.write_bytes(queue.encode(altered))
            with self.assertRaises(ValueError):
                self.activate()
        self.transport.assert_not_called()
        self.assertFalse((self.root / "activated").exists())

    def test_exact_budget_private_projection_and_repeatable_discard(self):
        self.activate()
        self.assertEqual(self.approvals, {t["machine"]: (5, 5) for t in self.targets})
        with self.operator() as host:
            self.assertEqual(host.control()[0]["budget"], 5)
            case = queue.read(host.state_dir / "checkpoint")
            self.assertEqual(set(case), {"nonce", "jobs", "limit"})
            self.assertTrue(all(set(job) == {"node", "add", "deps"} for job in case["jobs"]))
            self.assertNotIn("private history", json.dumps(case))
        discard = queue.abandon(self.root, self.cli)
        self.assertEqual(discard["results"], [])
        self.assertEqual(discard, queue.abandon(self.root, self.cli))
        with self.assertRaises(ValueError):
            self.step()
        self.assertEqual(self.origins, {})

    @isolated
    def test_uncertain_last_send_after_four_confirmations_prevents_clean_abandon(self):
        self.activate()
        self.lose_last_send = True
        for _ in range(32):
            self.assertIsNone(self.step())
            if len(self.sends) == 3:
                break
        self.assertEqual(len(self.sends), 3)
        with self.assertRaisesRegex(ValueError, "Unresolved effect"):
            queue.abandon(self.root, self.cli)
        with self.operator() as host:
            self.assertFalse(host.active(host.generation))
            self.assertEqual([r["state"] for r in host.audit()], ["confirmed"] * 4 + ["unknown"])
            self.assertEqual([r["action"] for r in host.control()], ["install", "revoke"])
        self.assertFalse((self.root / "cancelled").exists())
        self.assertFalse((self.root / "proof").exists())

    @isolated
    def test_authenticated_result_without_delivery_evidence_cannot_be_returned(self):
        self.activate()
        self.lose_last_send = True
        # The SDK can collect the answer independently. This handback still
        # requires the original terminal delivery receipt for every message.
        with self.assertRaisesRegex(ValueError, "Unverified job result"):
            self.finish()
        with self.operator() as host:
            last = host.audit()[-1]
            self.assertEqual((last["state"], last["result"], last["delivery"]), ("confirmed", 6, "unknown"))
        self.assertEqual(len(self.sends), 3)
        self.assertFalse((self.root / "proof").exists())

    @isolated
    def test_duplicate_guest_result_is_rejected_before_publication(self):
        self.activate()
        step = queue.Host.step

        def duplicate(host):
            reply = step(host)
            if reply["status"] == "ready":
                reply["completed"][1] = reply["completed"][0]
            return reply

        with patch.object(queue.Host, "step", duplicate), self.assertRaisesRegex(ValueError, "Unverified handback"):
            self.finish()
        self.assertFalse((self.root / "proof").exists())
        self.assertEqual(len(self.finish()["results"]), 3)
        self.assertEqual(len(self.sends), 3)

    @isolated
    def test_proof_survives_partial_closure_without_reopening_the_queue(self):
        self.activate()
        self.interrupt_revoke = True
        with self.assertRaisesRegex(TimeoutError, "lost contact during closure"):
            self.finish()
        path = self.root / "proof"
        proof = queue.read(path)
        self.assertEqual(proof["evidence"]["remaining"], [40, 50])
        a, b = [t["machine"] for t in self.targets]
        self.assertCountEqual(self.revocations, [a, b])
        self.assertEqual([(m, p) for m, p, _ in self.sends], [(a, "Add 0 and 1"), (b, "Add 0 and 1"),
                                                               (a, "Add 2 and 4")])
        self.enterContext(patch.object(queue.Host, "step", side_effect=AssertionError("guest restarted")))
        self.enterContext(patch.object(queue.Host, "pump", side_effect=AssertionError("effects reopened")))
        for hold, snapshot in self.changed_source():
            with self.assertRaises(ValueError):
                queue.step(self.root, self.cli, hold, snapshot)
        self.assertCountEqual(self.revocations, [a, b])
        release = self.step()
        self.assertCountEqual(self.revocations, [a, a, b])
        self.assertEqual(release, dict(team=self.snapshot["team_id"], transfer=self.hold["transfer"],
            expected_revision=7, request_id=str(uuid.uuid5(uuid.UUID(self.hold["transfer"]), "return")),
            results=[dict(node=n, receipt=s[2], note=f"Result {r}")
                     for n, r, s in zip((10, 20, 30), (1, 1, 6), self.sends, strict=True)]))
        self.transport.side_effect = AssertionError("owner contacted after closure")
        with self.operator() as host:
            self.assertEqual([(r["action"], r["budget"]) for r in host.control()],
                             [("install", 5), ("revoke", 0), ("remove", 0)])
        for field, value in (("state", "unknown"), ("request", self.sends[0][2]), ("result", None)):
            changed = deepcopy(proof)
            changed["evidence"]["records"][-1][field] = value
            path.write_bytes(queue.encode(changed))
            with self.assertRaises(ValueError):
                self.step()
        path.write_bytes(queue.encode(proof))
        self.assertEqual(self.step(), release)


if __name__ == "__main__":
    unittest.main()
