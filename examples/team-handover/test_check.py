"""Use the real operator ledger with a scripted owner and no native processes."""

from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import check
import proof

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    from scripts.extensions.provider_lab.session_host import Host


def uid():
    return str(uuid.uuid4())


class Verification(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name) / "installation"
        self.cli = self.root.parent / "unused-cli"
        self.machine, self.ticket = uid(), uid()
        self.result = 42
        self.case = dict(nonce=uid(), left=19, right=23, reported=42)
        self.effects = []
        self.admissions = []
        self.enterContext(patch.object(Host, "_run", side_effect=self.owner))
        program = Path(check.__file__)
        review = dict(package="fixture.check", project=uid(), sha256=sha256(program.read_bytes()).hexdigest(),
                      limit=2, per_hour=2, expires=int(time.time()) + 600,
                      targets=[dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp")])])
        self.host = Host.install(self.root, program, review, cli=self.cli)
        self.generation = self.host.generation
        self.addCleanup(self.host.close)
        self.host.state_dir.mkdir()
        self.path = self.host.state_dir / "checkpoint"
        self.path.write_text(json.dumps(self.case))

    def owner(self, argv, data):
        if argv[-1] == "version":
            return b"fixture"
        if "inspect" in argv:
            return json.dumps(dict(self.origin, agent="codex", cwd="/tmp", activity="idle")).encode()
        self.assertEqual(argv[1:3], ["extension", "provider"])
        op = argv[3]
        body = json.loads(data) if data else {}
        if op == "--describe":
            return b'{"sessionAuthority":{"api":"session.owner/1"}}'
        if op == "authorize":
            reply = dict(owner=self.machine, grant=uid(), key=body["key"])
        elif op == "start":
            self.admissions.append(op)
            self.origin = dict(machine_id=self.machine, launch_id=body["request"], name="codex/demo/check",
                               session_id=uid(), run_id=uid(), conversation_id=uid(), fingerprint="f"*64)
            reply = dict(status="started", request=body["request"], owner=self.machine, **self.origin)
        elif op == "origin":
            reply = self.origin
        elif op == "expect":
            reply = dict(ticket=self.ticket)
        elif op == "send":
            self.admissions.append(op)
            self.message = body
            wire = json.loads(body["wire"])
            self.assertEqual(wire["text"].splitlines()[:3], ["Add 19 and 23", "", "Zerus result ticket " + self.ticket])
            reply = dict(status="submitted", request_id=body["request"], transport="terminal",
                         digest=sha256(body["wire"].encode()).hexdigest(), **self.origin)
        elif op == "receipt":
            self.assertEqual(body["request"], self.message["request"])
            self.assertEqual(body["input_sha256"], self.message["input_sha256"])
            if self.result is None:
                raise TimeoutError("lost result reply")
            reply = dict(status="confirmed", active=True, value=self.result)
        elif op == "revoke":
            reply = dict(status="revoked")
        else:
            self.fail(op)
        return json.dumps(reply).encode()

    def step(self, lose=None):
        port = self.host.connect(self.generation)
        calls = []

        def call(request):
            calls.append(request["op"])
            self.assertLessEqual(len(calls), 4)
            if request["op"] in ("start", "send"):
                self.assertNotIn(request["op"], self.effects)
                self.effects.append(request["op"])
            reply = port(request)
            if request["op"] == lose:
                raise TimeoutError("lost guest reply")
            return reply

        return check.native_step(self.path, call)

    def finish(self):
        for _ in range(8):
            report = self.step()
            if "verdict" in report:
                return report
            self.assertEqual(report, {"status": "waiting"})
            self.host.pump()
        self.fail("no result")

    def test_exact_answer_survives_lost_replies_and_restart(self):
        with self.assertRaises(TimeoutError):
            self.step(lose="start")
        self.host.pump()
        self.host.pump()
        with self.assertRaises(TimeoutError):
            self.step(lose="send")
        self.host.pump()
        self.result = None
        self.host.pump()
        with self.assertRaises(ValueError):
            proof.verify(self.host, self.generation, self.case)
        self.host.close()
        self.host = Host(self.root, cli=self.cli)
        self.addCleanup(self.host.close)
        self.result = 42
        self.assertEqual(self.finish(), dict(verdict="accept", result=42))
        saved = proof.verify(self.host, self.generation, self.case)
        self.assertEqual(saved["request"], self.message["request"])
        self.assertEqual(saved["digest"], self.message["input_sha256"])
        self.assertEqual(saved["wire_digest"], sha256(self.message["wire"].encode()).hexdigest())
        self.assertEqual(saved["launch"], self.origin["launch_id"])
        self.assertEqual(saved["result"], 42)
        for secret in (self.ticket, self.message["key"], "Add 19"):
            self.assertNotIn(secret, json.dumps(saved))
        self.host.revoke()
        with self.assertRaises(ValueError):
            proof.verify(self.host, self.generation, self.case)
        self.assertEqual(self.step(), {"status": "blocked"})
        self.assertEqual(self.effects, ["start", "send"])
        self.assertEqual(self.admissions, self.effects)

    def test_verdict_uses_the_worker_answer_including_zero(self):
        self.result = 0
        self.assertEqual(self.finish(), dict(verdict="return", result=0))
        saved = proof.verify(self.host, self.generation, self.case)
        self.assertEqual((saved["verdict"], saved["result"]), ("return", 0))

    def test_missing_receipt_after_reservation_never_reissues(self):
        with self.assertRaises(TimeoutError):
            self.step(lose="receipt")
        self.assertEqual(self.step(), {"status": "blocked"})
        self.path.write_text(json.dumps(dict(self.case, nonce=uid())))
        self.assertEqual(self.step(), {"status": "blocked"})
        self.assertFalse(self.effects)
        self.assertFalse(self.host.audit())

    def test_different_case_generation_or_audit_cannot_claim_a_result(self):
        self.finish()
        for change in (dict(nonce=uid()), dict(left=18), dict(reported=0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                proof.verify(self.host, self.generation, dict(self.case, **change))
        with self.assertRaises(ValueError):
            proof.verify(self.host, uid(), self.case)
        first, last = self.host.audit()
        for change in (dict(result=0), dict(machine=uid()), dict(program_digest="b"*64), dict(id=first["id"]),
                       dict(request=first["request"]), dict(generation=uid()), dict(wire_digest=None),
                       dict(digest="a"*64), dict(delivery="unknown"), dict(state="unknown")):
            with self.subTest(change=change), patch.object(self.host, "audit", return_value=[first, dict(last, **change)]):
                with self.assertRaises(ValueError):
                    proof.verify(self.host, self.generation, self.case)
        with patch.object(self.host, "audit", return_value=[first, last, last]), self.assertRaises(ValueError):
            proof.verify(self.host, self.generation, self.case)

    def test_malformed_checkpoint_never_reaches_the_port(self):
        for change in (dict(nonce=uuid.uuid4().hex), dict(nonce=str(uuid.UUID(int=0))), dict(left=True),
                       dict(left=2**32 - 1), dict(right=-1), dict(reported=2**32), dict(other=0)):
            case = dict(self.case, **change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                proof.validate_case(case)
            self.path.write_text(json.dumps(case))
            self.assertEqual(check.native_step(self.path, self.fail), {"status": "blocked"})
        for raw in ('{"left":1,' + json.dumps(self.case)[1:], " " * 1025 + json.dumps(self.case), "{}"):
            self.path.write_text(raw)
            self.assertEqual(check.native_step(self.path, self.fail), {"status": "blocked"})


if __name__ == "__main__":
    unittest.main()
