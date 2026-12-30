"""The isolated policy recommends. The original lead makes one conditional write."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from test_lead_offer import example

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import lead_route as subject


class Placement(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "decision"
        self.status, self.queue = example()
        self.team = self.status["team"]["id"]
        self.revision = self.status["team"]["revision"]
        self.calls = []
        self.failure = None
        self.cli = self.enterContext(patch.object(subject, "_cli", side_effect=self.invoke))

    def invoke(self, *args, request=None):
        if request is None:
            if args == ("team", "status", "--team", self.team, "--bundle"):
                return self.status
            self.assertEqual(args, ("team", "queue", "--team", self.team, "--limit", "33"))
            return self.queue
        self.assertIn(args, [("team", "route", "--session-only"),
                             ("team", "route", "--session-only", "--check")])
        self.assertTrue((self.root / "issued").exists())
        self.calls.append((args[-1], request))
        if self.failure:
            raise self.failure
        return dict(ok=True, actor=self.status["actor"], team=self.team, revision=self.revision + 1)

    def prepare(self):
        with patch.object(subject.lead_selector, "positions", return_value=dict(node=2, member=2)):
            return subject.prepare(self.root, self.team, Path("policy"), "c" * 64)["route"]

    def test_one_assignment_only_and_no_unrelated_effect(self):
        route = self.prepare()
        self.assertEqual(route["node"], 1)
        self.assertEqual(route["assignee"], "m2")
        self.assertEqual(route["deps"], [])
        self.assertEqual(route["writes"], [])
        self.assertEqual(subject.operate(self.root, "check")["state"], "prepared")
        result = subject.operate(self.root, "apply")
        self.assertEqual(result["state"], "routed")
        for action in ("apply", "check", "cancel"):
            self.assertEqual(subject.operate(self.root, action), result)
        self.assertEqual(self.calls, [("--session-only", route)])

    def test_cancel_before_issue_is_terminal(self):
        self.prepare()
        self.assertEqual(subject.operate(self.root, "cancel")["state"], "cancelled")
        self.assertEqual(subject.operate(self.root, "apply")["state"], "cancelled")
        self.assertFalse(self.calls)

    def test_intervening_edit_and_restoration_still_supersede_the_choice(self):
        self.prepare()
        self.status["team"]["revision"] += 2
        self.assertEqual(subject.operate(self.root, "apply")["state"], "stale")
        self.assertFalse(self.calls)

    def test_rebound_member_at_same_revision(self):
        self.prepare()
        self.status["members"][1]["session"]["session_id"] = "run_id:replacement"
        self.assertEqual(subject.operate(self.root, "apply")["state"], "stale")
        self.assertFalse(self.calls)

    def test_changed_while_reading(self):
        latest = dict(self.status, team=dict(self.status["team"], revision=self.revision + 1))
        self.cli.side_effect = [self.status, self.queue, latest]
        with self.assertRaisesRegex(ValueError, "changed"):
            self.prepare()
        self.assertFalse(self.root.exists())

    def test_native_race_refusal_is_terminal(self):
        self.prepare()
        self.cli.side_effect = [self.status, self.queue, self.status,
                                dict(ok=False, error=dict(code="stale_revision"))]
        self.assertEqual(subject.operate(self.root, "apply")["state"], "stale")
        self.assertEqual(subject.operate(self.root, "check")["state"], "stale")

    def test_lost_reply_uses_exact_receipt_without_second_attempt(self):
        route = self.prepare()
        self.failure = TimeoutError()
        with self.assertRaises(TimeoutError):
            subject.operate(self.root, "apply")
        self.failure = None
        self.queue["rows"].clear()
        result = subject.operate(self.root, "apply")
        self.assertEqual(result["state"], "routed")
        self.assertEqual(self.calls, [("--session-only", route), ("--check", route)])

    def test_missing_receipt_never_reissues_even_if_killed_before_call(self):
        route = self.prepare()
        subject.record(self.root / "issued", route)
        self.failure = ValueError("not found")
        for action in ("apply", "check", "cancel"):
            with self.assertRaises(ValueError):
                subject.operate(self.root, action)
        self.assertEqual(self.calls, [("--check", route)] * 3)
        self.assertFalse((self.root / "outcome").exists())

    def test_corrupt_intent_wrong_actor_or_wrong_revision_cannot_confirm(self):
        route = self.prepare()
        subject.record(self.root / "issued", dict(route, assignee="m1"))
        with self.assertRaisesRegex(ValueError, "Changed request"):
            subject.operate(self.root, "check")
        self.assertFalse(self.calls)
        (self.root / "issued").write_bytes(subject.encode(route))
        for actor, revision in (({"kind": "person"}, self.revision + 1),
                                (self.status["actor"], self.revision + 2)):
            self.cli.side_effect = [dict(ok=True, actor=actor, team=self.team, revision=revision)]
            with self.assertRaisesRegex(ValueError, "Unconfirmed"):
                subject.operate(self.root, "check")
        self.assertFalse((self.root / "outcome").exists())


class Wire(unittest.TestCase):
    def test_native_refusals(self):
        for code in ("duplicate", "not_found", "storage_failed", "stale_revision"):
            raw = json.dumps(dict(ok=False, error=dict(code=code))).encode()
            with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 1, raw)):
                if code == "stale_revision":
                    self.assertFalse(subject._cli("team", "route", request={"id": 1})["ok"])
                else:
                    with self.assertRaises(ValueError):
                        subject._cli("team", "route", request={"id": 1})

    def test_digest_change_before_sandbox(self):
        selector = subject.lead_selector
        with patch.object(selector.channel, "Worker") as worker:
            with self.assertRaisesRegex(ValueError, "changed"):
                selector.positions(2, 2, selector.POLICY, "0" * 64)
            worker.assert_not_called()

    @unittest.skipUnless(sys.platform == "linux" and any(
        os.environ.get(name) == "1" for name in ("ZERUS_LAB_BWRAP", "ZERUS_TEST_BWRAP")),
        "requires opt-in Linux Bubblewrap")
    def test_independent_programs_choose_different_orders(self):
        selector = subject.lead_selector
        for filename, expected in (("last_ready.py", (32, 3)), ("first_ready.py", (1, 1))):
            policy = selector.POLICY.with_name(filename)
            position = selector.positions(32, 3, policy, selector.digest(policy.read_bytes()))
            self.assertEqual((position["node"], position["member"]), expected)


if __name__ == "__main__":
    unittest.main()
