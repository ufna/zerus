"""Use the SDK ledger with synthetic session owners and no native commands."""

from contextlib import closing
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import queue_proof as proof

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    from scripts.extensions.provider_lab.session_host import Host


def uid():
    return str(uuid.uuid4())


class Fixture(Host):
    def _call(self, machine, args, data=None, *, plain=False):
        if args == ["version"]:
            return "fixture"
        if args[0] == "inspect":
            return dict(self.origins[args[1]], agent="codex", cwd="/tmp", activity="idle")
        op = args[2]
        body = json.loads(data) if data else {}
        if op == "--describe":
            return {"sessionAuthority": {"api": "session.owner/1"}}
        if op == "authorize":
            return dict(owner=machine, grant=uid(), key=body["key"])
        if op == "start":
            name = "codex/example/" + str(len(self.origins))
            self.origins[name] = dict(machine_id=machine, launch_id=body["request"], name=name,
                                      session_id=uid(), run_id=uid(), conversation_id=uid(), fingerprint="f"*64)
            return dict(status="started", request=body["request"], owner=machine, **self.origins[name])
        if op == "origin":
            return self.origins[args[3]]
        if op == "expect":
            return dict(ticket=uid())
        if op == "send":
            return dict(status="submitted", request_id=body["request"], transport="terminal",
                        digest=sha256(body["wire"].encode()).hexdigest(), **body["origin"])
        if op == "receipt":
            return dict(status="confirmed", active=True, value=self.answer)
        if op == "revoke":
            return {"status": "revoked"}
        raise AssertionError(op)


class QueueProof(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "installation"
        self.cli = self.root.parent / "unused-cli"
        # The two independent jobs have identical questions and different IDs.
        self.case = dict(nonce=uid(), limit=4, jobs=[
            dict(node=40, add=2, deps=[30]), dict(node=10, add=1, deps=[]),
            dict(node=20, add=1, deps=[]), dict(node=30, add=4, deps=[10, 20]),
            dict(node=60, add=8, deps=[50]), dict(node=50, add=7, deps=[40])])

    def install(self, count=2):
        program = Path(__file__).with_name("scheduler.py")
        limit = self.case["limit"]
        approval = dict(package="example.queue", project=uid(), sha256=sha256(program.read_bytes()).hexdigest(),
                        expires=int(time.time()) + 600, limit=limit + min(limit, count),
                        targets=[dict(machine=uid(), slots=[dict(agent="codex", folder="/tmp")])
                                 for _ in range(count)])
        self.host = Fixture.install(self.root, program, approval, cli=self.cli)
        self.addCleanup(self.host.close)
        self.host.origins = {}
        self.generation = self.host.generation

    def dispatch(self, jobs):
        port = self.host.connect(self.generation)

        def reserve(op, key, **fields):
            raw = json.dumps([op, self.case, key], sort_keys=True, separators=(",", ":")).encode()
            body = dict(op=op, id=sha256(raw).hexdigest(), **fields)
            self.assertEqual(port(body), {"status": "unknown"})
            self.host.pump()
            self.host.pump()
            return port(dict(op="receipt", request=body))

        targets = list(self.host.targets)
        sessions = []
        for i, (node, text, answer) in enumerate(jobs):
            slot = i % len(targets)
            if i < len(targets):
                sessions.append(reserve("start", slot, target=targets[slot])["session"])
            self.host.answer = answer
            self.assertEqual(reserve("send", node, session=sessions[slot], text=text),
                             dict(status="confirmed", result=answer))

    def complete(self):
        self.install()
        # A legal order different from the example scheduler's tie-break.
        self.dispatch([(20, "Add 0 and 1", 1), (10, "Add 0 and 1", 1),
                       (30, "Add 2 and 4", 6), (40, "Add 6 and 2", 8)])
        return proof.verify(self.host, self.generation, self.case)

    def test_exact_results_survive_removal_and_reopen(self):
        saved = self.complete()
        self.assertEqual(saved["completed"], [dict(node=n, result=r) for n, r in [(20, 1), (10, 1), (30, 6), (40, 8)]])
        self.assertEqual(saved["remaining"], [60, 50])
        machines = [t["machine"] for t in self.host.targets.values()]
        self.assertEqual([r["machine"] for r in saved["records"]], [machines[i] for i in (0, 0, 1, 1, 0, 1)])
        self.assertNotIn("Add ", json.dumps(saved))
        with self.assertRaises(ValueError):
            proof.verify_closed(self.host, self.generation, self.case, saved)
        self.host.revoke()
        with self.assertRaises(ValueError):
            proof.verify_closed(self.host, self.generation, self.case, saved)
        self.host.remove()
        self.host.close()
        with closing(Fixture(self.root, cli=self.cli)) as reopened, patch.object(
                reopened, "connect", side_effect=AssertionError("reopened port")):
            self.assertIsNone(proof.verify_closed(reopened, self.generation, self.case, json.loads(json.dumps(saved))))
            with self.assertRaises(ValueError):
                proof.verify(reopened, self.generation, self.case)
            for key, value in (("completed", [dict(node=20, result=1)]), ("remaining", [50, 60]),
                               ("nonce", uid()), ("case_digest", "b"*64), ("generation", uid())):
                with self.subTest(key=key), self.assertRaises(ValueError):
                    proof.verify_closed(reopened, self.generation, self.case, dict(saved, **{key: value}))
            for key, value in (("wire_digest", "a"*64), ("request", uid()), ("result", True)):
                altered = deepcopy(saved)
                altered["records"][1][key] = value
                with self.subTest(key=key), self.assertRaises(ValueError):
                    proof.verify_closed(reopened, self.generation, self.case, altered)

    def test_changed_control_receipt_or_audit_refuses(self):
        self.complete()

        def verify():
            return proof.verify(self.host, self.generation, self.case)

        install, = self.host.control()
        for change in (dict(package="other"), dict(budget=7), dict(generation=uid()), dict(scope_digest="a"*64)):
            with patch.object(self.host, "control", return_value=[dict(install, **change)]), self.assertRaises(ValueError):
                verify()
        rows = self.host.audit()
        for change in (dict(machine=uid()), dict(state="unknown"), dict(request=rows[0]["request"]),
                       dict(delivery="unknown"), dict(result=True), dict(result=None), dict(digest="a"*64),
                       dict(wire_digest=None), dict(wire_digest=rows[3]["wire_digest"]),
                       dict(id=rows[3]["id"]), dict(program_digest="b"*64)):
            altered = [rows[0], dict(rows[1], **change), *rows[2:]]
            with patch.object(self.host, "audit", return_value=altered), self.assertRaises(ValueError):
                verify()
        for altered in (rows[:-1], rows + rows[-1:]):
            with patch.object(self.host, "audit", return_value=altered), self.assertRaises(ValueError):
                verify()
        with patch.object(self.host, "connect", return_value=lambda request: {"status": "unknown"}):
            with self.assertRaises(ValueError):
                verify()
        with self.assertRaises(ValueError):
            proof.verify(self.host, self.generation, dict(self.case, nonce=uid()))

    def test_valid_receipts_cannot_bypass_dependencies(self):
        self.install()
        self.dispatch([(30, "Add 2 and 4", 6), (10, "Add 0 and 1", 1),
                       (20, "Add 0 and 1", 1), (40, "Add 6 and 2", 8)])
        with self.assertRaises(ValueError):
            proof.verify(self.host, self.generation, self.case)

    def test_maximum_queue_and_request_budget(self):
        nodes = list(range(2**32 - 16, 2**32))
        jobs = [dict(node=n, add=9999, deps=nodes[:i]) for i, n in enumerate(nodes)]
        self.case = dict(nonce=uid(), limit=len(jobs), jobs=jobs)
        self.install()
        self.dispatch([(n, f"Add {9999 * (2**i - 1)} and 9999", 9999 * 2**i) for i, n in enumerate(nodes)])
        saved = proof.verify(self.host, self.generation, self.case)
        self.assertEqual(len(saved["records"]), 18)
        self.assertEqual(saved["remaining"], [])
        self.host.remove()
        proof.verify_closed(self.host, self.generation, self.case, saved)

    def test_wrong_question_or_wrong_answer_fails_even_with_confirmed_receipts(self):
        self.case["limit"] = 1
        for text, value in (("Add 1 and 0", 1), ("Add 0 and 1", 2)):
            with self.subTest(text=text):
                self.root = self.root.parent / uid()
                self.install(count=1)
                self.dispatch([(10, text, value)])
                with self.assertRaises(ValueError):
                    proof.verify(self.host, self.generation, self.case)

    def test_whole_graph_must_be_valid_including_unfinished_tail(self):
        for change in (dict(limit=True), dict(limit=7), dict(nonce=uuid.uuid4().hex),
                       dict(jobs=[]), dict(jobs=self.case["jobs"] * 3)):
            with self.assertRaises(ValueError):
                proof.validate_case(dict(self.case, **change))
        for change in (dict(node=10), dict(node=0), dict(node=2**32), dict(add=10000), dict(add=False),
                       dict(deps=[True]), dict(deps=[40, 40]), dict(deps=[99]), dict(deps=[60])):
            case = deepcopy(self.case)
            case["jobs"][-1].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                proof.validate_case(case)


if __name__ == "__main__":
    unittest.main()
