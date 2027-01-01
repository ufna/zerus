"""Private planning rounds through the real SDK worker, with only the session owner scripted."""

import json
import os
import sys
import unittest
from unittest.mock import patch

import configure
import control
import lead
import planner
import test_control
import test_new_team


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Linux and opted-in Bubblewrap worker required")
class PlannerFlow(unittest.TestCase):
    def setUp(self):
        f = self.fixture = test_control.Control()
        self.addCleanup(f.doCleanups)
        with patch.object(f, "owner", self.owner):
            f.setUp()
        f.folder.chmod(0o700)
        del f.scope["program"]
        f.scope.update(targets=f.scope["targets"][:1], limit=3)
        self.origin = f.scope["targets"][0]["slots"][0]["existing"]
        f.origins = {self.origin["name"]: self.origin}
        f.config.write_bytes(control.encode(f.scope))
        f.secrets.extend(["private-brief", "private-goal"])
        self.sent = {}
        self.result = None
        self.briefs = {}
        for n in (1, 2):
            path = self.briefs[n] = f.root / f"request-{n}.txt"
            path.touch(mode=0o600)
            path.write_bytes(f"private-brief {n}\nPrepare café notes.\n".encode())

    def owner(self, argv, stdin):
        f = self.fixture
        verb = argv[3] if argv[1:3] == ["extension", "provider"] else None
        if verb == "expect":
            f.ticket = test_control.ident()
            f.secrets.append(f.ticket)
        response = test_control.Control.owner(f, argv, stdin)
        if verb == "send":
            body = json.loads(stdin)
            self.assertNotIn(body["request"], self.sent)
            n = len(self.sent) + 1
            self.assertEqual(body["origin"], self.origin)
            path = f.folder / f"brief-{n}.txt"
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(path.read_bytes(), self.briefs[n].read_bytes())
            text = json.loads(body["wire"])["text"]
            prompt, ticket = text.split("\n\nZerus result ticket ", 1)
            self.assertEqual(prompt, lead.prompt(n, control.digest(path.read_bytes())))
            self.assertNotIn("private-brief", text)
            self.assertNotIn(str(f.root), text)
            self.assertTrue(ticket.startswith(f.ticket + "\n"))
            self.sent[body["request"]] = n
        if verb == "receipt":
            self.assertEqual(self.sent[json.loads(stdin)["request"]], len(self.sent))
            if self.result is None:
                return control.encode(dict(status="waiting", active=True))
            return control.encode(dict(status="confirmed", active=True, value=self.result))
        return response

    def cli(self, action, *options, fail=False):
        # Reuse the fixture's JSON, output bound and secret checks for each fresh invocation.
        with patch.object(control, "main", planner.main):
            answer = self.fixture.cli(action, *options, fail=fail)
        if action != "plan":
            self.assertNotIn(str(self.fixture.root), str(answer))
            self.assertNotIn("program", answer)
        return answer

    def review(self):
        answer = self.cli("plan", *self.fixture.config_args)
        self.assertEqual(answer["scope"]["review"]["package"], "whitewh.lead")
        self.assertEqual(answer["scopeSha256"], control.digest(control.encode(answer["scope"])))
        return answer["scopeSha256"]

    def install(self):
        f = self.fixture
        scope = self.review()
        self.assertFalse(f.calls)
        self.assertFalse(f.operator.exists())
        self.assertEqual(self.cli("install", *f.config_args, "--scope", scope)["status"], "active")
        self.assertEqual(self.cli("status")["scopeSha256"], scope)
        self.assertEqual(f.calls.count("authorize"), 1)
        self.assertFalse(self.cli("audit")["rows"])
        self.assertFalse(list(f.folder.iterdir()))
        self.assertNotIn("start", f.calls)

    def step(self, n=1, *options, fail=False):
        return self.cli("run", "--round", n, "--brief", self.briefs[n], *options, fail=fail)

    def await_send(self, n=1):
        self.result = None
        for _ in range(5):
            report = self.step(n)
            if report["status"] != "working":
                break
        self.assertEqual(report, dict(status="waiting", round=n, sha256=control.digest(self.briefs[n].read_bytes())))
        self.assertEqual(self.fixture.messages, [self.origin["name"]] * n)
        self.assertEqual(self.fixture.calls.count("start"), 1)
        self.assertEqual(self.fixture.calls.count("expect"), n)

    def propose(self, n=1, raw=None):
        if raw is None:
            data = dict(test_new_team.plan(), goal=f"private-goal {n}")
            raw = json.dumps(data, ensure_ascii=False, indent=2).encode() + b"\n"
        path = self.fixture.folder / f"proposal-{n}.json"
        path.touch(mode=0o600, exist_ok=False)
        path.write_bytes(raw)
        return path

    def test_two_rounds_require_both_evidence_and_reply_then_replay_only_saved_bytes(self):
        f = self.fixture
        self.install()
        replies = {}
        for n in (1, 2):
            self.await_send(n)
            path = self.propose(n)
            raw = path.read_bytes()
            saved = f.operator / f"plan-{n}.json"
            self.assertEqual(self.step(n)["status"], "waiting")
            self.assertFalse(saved.exists())
            if n == 1:
                self.assertEqual(self.step(2, fail=True), {"error": "unexpected_round"})
                self.assertFalse((f.folder / "brief-2.txt").exists())
            self.result = 1
            reply = replies[n] = self.step(n)
            self.assertEqual(reply["status"], "ready")
            self.assertEqual((reply["round"], reply["result"]), (n, 1))
            self.assertEqual(reply["sha256"], control.digest(self.briefs[n].read_bytes()))
            self.assertEqual(reply["proposalSha256"], control.digest(raw))
            self.assertEqual(saved.read_bytes(), raw)
            self.assertEqual(saved.stat().st_mode & 0o777, 0o600)
            review, program = configure.prepare_plan(saved)
            self.assertEqual(reply["programSha256"], control.digest(program))
            self.assertEqual(reply["onePass"], review["onePass"])
            path.write_bytes(b"{}")
            self.assertEqual(self.step(n), reply)
            self.assertEqual(saved.read_bytes(), raw)
        self.assertEqual(self.step(), replies[1])
        self.assertNotEqual(replies[1]["programSha256"], replies[2]["programSha256"])
        self.assertEqual([r["id"] for r in self.cli("audit")["rows"]], ["lead", "proposal-1", "proposal-2"])
        self.assertEqual(f.calls.count("send"), 2)
        self.assertEqual(self.cli("status")["remaining"], 0)
        self.assertEqual(self.cli("revoke")["status"], "revoked")
        self.step(2, fail=True)
        self.assertEqual(self.cli("remove")["status"], "removed")

    def test_wrong_approval_folder_and_brief_fail_before_delivery(self):
        f = self.fixture
        self.step(fail=True)
        old = self.review()
        self.origin["conversation_id"] = test_control.ident()
        f.config.write_bytes(control.encode(f.scope))
        self.cli("install", *f.config_args, "--scope", old, fail=True)
        self.install()
        self.briefs[1].chmod(0o644)
        self.step(fail=True)
        self.briefs[1].chmod(0o600)
        self.step(1, "--steps", 129, fail=True)
        self.assertFalse(list(f.folder.iterdir()))
        self.assertEqual(self.step()["status"], "working")
        self.briefs[1].write_bytes(b"private-brief changed")
        self.assertEqual(self.step(fail=True), {"error": "changed_brief"})
        self.briefs[1].write_bytes((f.folder / "brief-1.txt").read_bytes())
        f.folder.rename(f.root / "previous")
        f.folder.mkdir(mode=0o700)
        self.assertEqual(self.step(fail=True), {"error": "changed_folder"})
        self.assertFalse(list(f.folder.iterdir()))
        self.assertNotIn("start", f.calls)
        self.assertFalse(f.messages)

    def test_limit_must_cover_the_conversation_in_one_hour(self):
        f = self.fixture
        for limit in (2, 3, 9):
            f.config.write_bytes(control.encode(dict(f.scope, limit=limit, per_hour=limit - 1)))
            self.assertEqual(self.cli("plan", *f.config_args, fail=True), {"error": "planning_rate_limit"})
            f.config.write_bytes(control.encode(dict(f.scope, limit=limit, per_hour=limit)))
            self.review()
        self.assertFalse(f.calls)

    def test_do_not_capture_a_reply_into_a_replacement_directory(self):
        f = self.fixture
        self.install()
        self.await_send()
        self.propose()
        self.result = 1
        original = planner.completed

        def move_then_publish(host, row):
            f.operator.rename(f.root / "prior")
            f.operator.mkdir(mode=0o700)
            (f.operator / "operator.db").touch(mode=0o600)
            return original(host, row)

        with patch.object(planner, "completed", move_then_publish):
            self.assertEqual(self.step(fail=True), {"error": "changed_installation"})
        self.assertFalse((f.operator / "plan-1.json").exists())

    def test_bad_json_and_refusal_are_final_even_if_the_file_changes(self):
        self.install()
        self.await_send()
        path = self.propose(raw=b'{"private-goal":')
        self.result = 1
        bad = self.step()
        self.assertEqual(bad["status"], "invalid")
        self.assertNotIn("programSha256", bad)
        path.unlink()
        self.propose()
        self.assertEqual(self.step(), bad)
        self.await_send(2)
        self.propose(2)
        self.result = 2
        self.assertEqual(self.step(2)["status"], "refused")
        self.assertFalse(list(self.fixture.operator.glob("plan-*.json")))

    def test_receipt_outage_and_interrupted_copy_recover_only_captured_bytes(self):
        f = self.fixture
        self.install()
        self.await_send()
        path = self.propose()
        raw = path.read_bytes()
        saved = f.operator / "plan-1.json"
        self.result = 1
        f.failure = "receipt"
        self.assertEqual(self.step()["status"], "waiting")
        self.assertFalse(saved.exists())
        f.failure = None
        saved.touch(mode=0o600)
        saved.write_bytes(b"occupied")
        self.assertEqual(self.step(fail=True), {"error": "conflicting_file"})
        self.assertEqual(saved.read_bytes(), b"occupied")
        # A later lookup restores the journalled proposal, even without the source.
        path.unlink()
        saved.unlink()
        self.assertEqual(self.step()["proposalSha256"], control.digest(raw))
        self.assertEqual(saved.read_bytes(), raw)
        self.assertEqual(f.calls.count("send"), 1)
        self.assertEqual(f.calls.count("expect"), 1)

    def test_preexisting_public_and_linked_proposals_are_never_imported(self):
        self.install()
        path = self.propose()
        self.assertEqual(self.step(fail=True), {"error": "occupied_proposal"})
        self.assertNotIn("start", self.fixture.calls)
        path.unlink()
        self.await_send()
        path = self.propose()
        path.chmod(0o644)
        self.result = 1
        self.assertEqual(self.step()["status"], "invalid")
        self.await_send(2)
        path.chmod(0o600)
        (self.fixture.folder / "proposal-2.json").symlink_to(path)
        self.result = 1
        self.assertEqual(self.step(2)["status"], "invalid")
        self.assertFalse(list(self.fixture.operator.glob("plan-*.json")))

    def test_proposal_created_between_round_admission_and_send_blocks_delivery(self):
        self.install()
        self.assertEqual(self.step()["status"], "working")
        path = self.propose()
        self.assertEqual(self.step(fail=True), {"error": "occupied_proposal"})
        self.assertTrue(path.exists())
        self.assertNotIn("expect", self.fixture.calls)
        self.assertNotIn("send", self.fixture.calls)
        self.assertFalse((self.fixture.operator / "plan-1.json").exists())


if __name__ == "__main__":
    unittest.main()
