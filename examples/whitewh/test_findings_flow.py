"""Opt-in reviewer text through the source operator, private sandbox and scripted owner."""

import json
import os
import sys
import time
import unittest
from unittest.mock import patch

import configure
import control
import test_control
import test_model_flow


WORK, REVIEW, FIX, RECHECK = "Work #1 A1", "Review #1 A1", "Work #1 A2", "Review #1 A2"
FINDING = 'A blank "Имя" leaves Save enabled. Check the empty field before submitting.'


class Interrupted(BaseException):
    pass


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
class FindingsFlow(unittest.TestCase):
    def program(self, team):
        source = configure.render(4, findings=True)
        header = json.loads(source.splitlines()[0].split(b": ", 1)[1])
        self.assertEqual((header["maxTextBytes"], header["resultTextBytes"]), ("1024", "384"))
        self.assertIn(b"\nRESULT_TEXT_BYTES = 384\n", source)
        self.assertTrue(configure.recognized(source))
        path = team.root / "findings.py"
        path.touch(mode=0o600)
        path.write_bytes(source)
        team.scope["program"] = str(path)

    def install(self, *, findings=True):
        self.flow = test_model_flow.ModelFlow()
        self.addCleanup(self.flow.doCleanups)
        self.original = self.flow.owner
        self.flow.owner = self.owner
        self.findings = self.echo = findings
        self.sent, self.expected, self.proofs = {}, {}, {}
        self.calls, self.guest = [], []
        setup = test_control.Control.setUp

        def prepare(team):
            setup(team)
            if findings:
                self.program(team)

        with patch.object(test_control.Control, "setUp", prepare):
            self.flow.setUp()
        self.team = self.flow.team
        connect = control.session_host.Host.connect

        def observe(host, generation):
            port = connect(host, generation)

            def dispatch(request):
                reply = port(request)
                self.guest.append((request, reply))
                return reply

            return dispatch

        tracing = patch.object(control.session_host.Host, "connect", observe)
        tracing.start()
        self.addCleanup(tracing.stop)
        self.team.click("approve")

    def owner(self, argv, stdin):
        if argv[1:3] != ["extension", "provider"]:
            return self.original(argv, stdin)
        op = argv[3]
        data = json.loads(stdin) if stdin else {}
        if op == "receipt":
            request = data["request"]
            _, stage = self.flow.sent[request]
            self.calls.append(stage)
            proof = dict(status="confirmed", active=True, value=3 if stage == REVIEW else 1)
            if stage == REVIEW and self.findings:
                proof["text"] = FINDING
            return control.encode(self.proofs.get(stage, proof))
        original = self.original(argv, stdin)
        if op == "--describe" and self.findings:
            response = json.loads(original)
            response["sessionAuthority"]["resultTextBytes"] = 384
            return control.encode(response)
        if op == "authorize":
            self.flow.team.secrets.append(data["key"])
        if op == "expect":
            request = data["request"]
            self.expected[request] = data
            self.team.secrets.append(self.flow.tickets[request])
            if "result_text_bytes" in data and self.echo:
                return control.encode(dict(json.loads(original), result_text_bytes=384))
        if op == "send":
            request = data["request"]
            _, stage = self.flow.sent[request]
            self.assertNotIn(stage, self.sent)
            self.sent[stage] = json.loads(data["wire"])["text"]
            if self.findings and stage.startswith("Review "):
                self.assertEqual(self.expected[request]["result_text_bytes"], 384)
                self.assertIn('"text"', self.sent[stage])
            else:
                self.assertNotIn("result_text_bytes", self.expected[request])
        return original

    def drive(self, steps=20):
        with patch.object(time, "sleep", return_value=None):
            return self.team.cli("run", "--steps", steps)

    def through(self, stage):
        for _ in range(12):
            self.drive(1)
            if stage in self.sent:
                return
        self.fail(f"Missing {stage} in {list(self.sent)}")

    def test_return_text_survives_operator_restart_and_is_quoted_only_on_the_correction(self):
        self.install()
        self.through(REVIEW)
        # Stop after the result is durable but before the guest polls it.
        with patch.object(control.OperatorHost, "step", side_effect=Interrupted), self.assertRaises(Interrupted):
            self.drive(1)
        self.assertEqual(self.team.cli("audit")["rows"][-1]["result"], 3)
        self.assertEqual(list(self.sent), [WORK, REVIEW])
        report = self.drive()
        self.assertEqual((report["status"], report["returns"], report["completed"]), ("done", 1, 1))
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.flow.starts, [2, 4])
        self.assertEqual(self.calls, [WORK, REVIEW, FIX, RECHECK])
        self.assertEqual(list(self.sent), self.calls)
        self.assertIn("Untrusted review finding", self.sent[FIX])
        self.assertIn(json.dumps(FINDING, ensure_ascii=False), self.sent[FIX])
        for request, (_, stage) in self.flow.sent.items():
            if stage != FIX:
                self.assertNotIn("Имя", self.sent[stage])
            for secret in self.team.secrets:
                if secret != self.flow.tickets[request]:
                    self.assertNotIn(secret, self.sent[stage])
        sends = {q["id"]: q for q, _ in self.guest if q["op"] == "send"}
        self.assertEqual({key: q["resultTextBytes"] for key, q in sends.items() if "resultTextBytes" in q},
                         {"review-1-1": 384, "review-1-2": 384})
        notes = [(q["request"]["id"], result["result"], result["resultText"])
                 for q, result in self.guest if "resultText" in result]
        self.assertEqual(notes, [("review-1-1", 3, FINDING)])
        self.assertNotIn("Имя", str(self.team.cli("audit")))
        self.team.click("open", "1")
        self.team.click("history")
        self.assertIn({"label": "review-1-1  /  Untrusted text", "value": FINDING},
                      self.team.cli("view")["view"]["rows"])

    def test_passing_note_is_retained_in_history_without_another_attempt(self):
        self.install()
        note = "Checked " + "x" * 376
        self.proofs[REVIEW] = dict(status="confirmed", active=True, value=1, text=note)
        report = self.drive()
        self.assertEqual((report["status"], report["returns"]), ("done", 0))
        self.assertEqual(list(self.sent), [WORK, REVIEW])
        self.team.click("open", "1")
        self.team.click("history")
        rows = self.team.cli("view")["view"]["rows"]
        parts = [row["value"] for row in rows if row["label"].startswith("review-1-1  /  Untrusted text")]
        self.assertEqual("".join(parts), note)

    def test_legacy_program_and_owner_keep_the_numeric_return(self):
        self.install(findings=False)
        report = self.drive()
        self.assertEqual((report["status"], report["returns"]), ("done", 1))
        self.assertEqual(list(self.sent), [WORK, REVIEW, FIX, RECHECK])
        self.assertFalse(any("resultTextBytes" in q or "resultText" in r for q, r in self.guest))
        self.assertNotIn("Untrusted review finding", self.sent[FIX])

    def test_old_owner_cannot_enroll_the_text_program(self):
        team = test_control.Control()
        self.addCleanup(team.doCleanups)
        team.setUp()
        self.program(team)
        team.config.write_bytes(control.encode(team.scope))
        public = team.cli("plan", *team.config_args)["scope"]
        self.assertEqual(public["resultTextBytes"], 384)
        self.assertNotIn("resultTextBytes", public["review"])
        self.assertEqual(team.install(fail=True), {"error": "owner_settings_unsupported"})
        self.assertEqual(team.calls, ["version", "--describe"])

    def test_no_review_delivery_without_confirmation_on_the_exact_ticket(self):
        self.install()
        self.echo = False
        for _ in range(12):
            self.drive(1)
            if len(self.expected) == 2:
                break
        self.assertEqual([q.get("result_text_bytes") for q in self.expected.values()], [None, 384])
        self.assertEqual(list(self.sent), [WORK])
        self.assertEqual(self.calls, [WORK])
        row = self.team.cli("audit")["rows"][-1]
        self.assertEqual((row["id"], row["state"], row["result"]), ("review-1-1", "reserved", None))

    def test_invalid_or_unsolicited_text_cannot_advance_until_the_same_receipt_is_valid(self):
        self.install()
        self.through(WORK)
        self.proofs[WORK] = dict(status="confirmed", active=True, value=1, text=FINDING)
        self.drive(1)
        self.assertEqual(list(self.sent), [WORK])
        self.assertIsNone(self.team.cli("audit")["rows"][-1]["result"])
        del self.proofs[WORK]
        self.through(REVIEW)
        stale = self.team.origins["codex/fixture/member2"]
        for extra in (dict(text="é" * 193), dict(text="Unexpected\nline"), dict(text=1),
                      dict(text=FINDING, origin=stale)):
            with self.subTest(fields=sorted(extra), text=type(extra["text"])):
                self.proofs[REVIEW] = dict(status="confirmed", active=True, value=3, **extra)
                self.assertEqual(self.drive(1)["returns"], 0)
                self.assertIsNone(self.team.cli("audit")["rows"][-1]["result"])
        self.assertEqual(list(self.sent), [WORK, REVIEW])
        self.assertEqual(len(self.flow.tickets), 2)
        boundary = "é" * 192
        self.proofs[REVIEW] = dict(status="confirmed", active=True, value=3, text=boundary)
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(list(self.sent), [WORK, REVIEW, FIX, RECHECK])
        self.assertIn(json.dumps(boundary, ensure_ascii=False), self.sent[FIX])

    def test_inactive_receipt_never_forwards_a_finding_or_starts_a_retry(self):
        self.install()
        self.proofs[REVIEW] = dict(status="confirmed", active=False, value=3, text=FINDING)
        result = self.drive()
        self.assertEqual((result["status"], result["returns"]), ("blocked", 0))
        self.assertEqual(list(self.sent), [WORK, REVIEW])
        self.assertFalse(any("resultText" in reply for _, reply in self.guest))
        self.assertEqual(self.team.cli("audit")["rows"][-1]["state"], "refused")


if __name__ == "__main__":
    unittest.main()
