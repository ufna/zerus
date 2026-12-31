"""Reconcile submitted Work through the private operator and a scripted native owner."""

from contextlib import closing
import json
import os
import sqlite3
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import control
import recovery
import test_control


WORK = "work-1-1"
TITLE = "Review the release notes for Zürich"
WAITING = dict(status="waiting", active=True)
PASSED = dict(status="confirmed", active=True, value=1)


class Interrupted(BaseException):
    """Simulate controller exit before its local receipt was committed."""


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Linux and opted-in Bubblewrap worker required")
class RecoveryFlow(unittest.TestCase):
    def setUp(self):
        ctl = self.ctl = test_control.Control()
        self.addCleanup(ctl.doCleanups)
        with patch.object(ctl, "owner", self.owner):
            ctl.setUp()
        self.lookups, self.tickets, self.answers = {}, {}, {}
        self.stages, self.abandons = [], []
        self.wait_for = {"Work #1 A1"}
        self.race = None
        self.installation = ctl.install()
        ctl.click("add", TITLE)
        ctl.click("approve")

    def owner(self, argv, stdin):
        ctl = self.ctl
        if argv[1:3] != ["extension", "provider"] or argv[3] not in ("expect", "send", "receipt", "abandon"):
            return test_control.Control.owner(ctl, argv, stdin)
        op = argv[3]
        body = json.loads(stdin)
        request = body["request"]
        if op == "expect":
            self.assertNotIn(request, self.lookups)
            self.lookups[request] = {k: body[k] for k in ("grant", "key", "request", "input_sha256")}
            ctl.ticket = self.tickets[request] = test_control.ident()
            ctl.secrets.append(ctl.ticket)
            return test_control.Control.owner(ctl, argv, stdin)
        if op == "send":
            self.assertNotIn(request, self.answers)
            text = json.loads(body["wire"])["text"]
            self.assertIn(self.tickets[request], text)
            stage = text.split(". ", 1)[0]
            self.stages.append(stage)
            self.answers[request] = WAITING if stage in self.wait_for else PASSED
            return test_control.Control.owner(ctl, argv, stdin)
        self.assertEqual(self.lookups[request], body)
        ctl.calls.append(op)
        if op == "receipt":
            return control.encode(self.answers[request])
        self.abandons.append(request)
        self.assertEqual(self.answers[request], WAITING)
        if self.race == "unavailable":
            raise OSError("no receipt " + ctl.ticket)
        if self.race == "settled":
            self.answers[request] = PASSED
            raise OSError("settled")
        self.answers[request] = dict(status="abandoned", active=False, late=None)
        if self.race == "lost":
            raise OSError("lost owner reply")
        if self.race == "interrupted":
            raise Interrupted
        return control.encode(dict(status="abandoned", active=False))

    def drive(self, steps=14):
        with patch.object(time, "sleep"):
            return self.ctl.cli("run", "--steps", steps)

    def row(self, effect=WORK):
        row, = [r for r in self.ctl.cli("audit")["rows"] if r["id"] == effect]
        return row

    def recover(self, action, scope=None, *, effect=WORK, fail=False):
        args = ["--effect", effect]
        if scope is not None:
            args.extend(["--scope", scope])
        # Reuse the control fixture's CLI status, bounded output and secret checks.
        with patch.object(control, "main", recovery.main):
            return self.ctl.cli(action, *args, fail=fail)

    def local(self, action, scope=None):
        args = self.ctl.args(action, "--effect", WORK)
        if scope is not None:
            args.extend(["--scope", scope])
        data = subprocess.check_output([sys.executable, "-IB", recovery.__file__, *args],
                                       cwd=self.ctl.root, timeout=10)
        return json.loads(data)

    def waiting(self):
        self.assertEqual(self.drive(5)["pending"], [WORK])
        row = self.row()
        self.request = row["request"]
        self.assertEqual((row["state"], row["delivery"], row["result"]), ("confirmed", "submitted", None))
        self.assertEqual(self.answers[self.request], WAITING)
        self.assertEqual(self.stages, ["Work #1 A1"])
        calls = self.ctl.calls.copy()
        self.review = self.recover("review")
        self.scope = self.review["scopeSha256"]
        self.assertEqual(self.scope, control.digest(control.encode(self.review["scope"])))
        self.assertEqual(self.recover("outcome", self.scope), {"status": "pending"})
        self.assertEqual(self.ctl.calls, calls)

    def held(self):
        report = self.drive()
        self.assertEqual((report["status"], report["held"], report["pending"]), ("blocked", [1], []))
        row = self.row()
        self.assertEqual((row["state"], row["delivery"], row["result"]), ("refused", "submitted", None))
        self.assertEqual(row["problem"], "result_abandoned")
        self.assertEqual(self.stages, ["Work #1 A1"])
        self.ctl.click("open", "1")
        view = self.ctl.cli("view")["view"]
        self.assertIn("reassign", {a["id"] for a in view["actions"]})
        self.assertIn("may still be running", str(view))

    def test_scoped_abandon_and_explicit_reassignment_get_a_fresh_send_and_independent_review(self):
        self.waiting()
        self.assertEqual(self.local("review"), self.review)
        scope = self.review["scope"]
        origin = self.ctl.origins["codex/fixture/member2"]
        self.assertEqual((scope["effect"], scope["task"], scope["attempt"], scope["slot"]), (WORK, 1, 1, 2))
        self.assertEqual((scope["generation"], scope["request"], scope["bodySha256"]),
                         (self.installation["generation"], self.request, self.lookups[self.request]["input_sha256"]))
        self.assertEqual((scope["machine"], scope["run"], scope["launch"]),
                         (self.ctl.machine, origin["run_id"], origin["launch_id"]))
        self.assertIn(TITLE, scope["text"])
        self.assertNotIn("Zerus result ticket", scope["text"])
        self.assertEqual(self.recover("apply", self.scope), {"status": "abandoned"})
        self.assertEqual(self.local("outcome", self.scope), {"status": "abandoned"})
        self.assertEqual(self.recover("apply", self.scope), {"status": "abandoned"})
        self.held()
        for value in ("3", "2 retry", "4 retry"):
            reply = self.ctl.cli("command", "--id", "reassign", "--offer", self.ctl.offer(), "--value", value)
            self.assertEqual(reply["status"], "refused")
        self.assertEqual(self.drive()["held"], [1])
        token = self.ctl.click("reassign", "3 retry")
        replay = self.ctl.cli("command", "--id", "reassign", "--offer", token, "--value", "3 retry")
        self.assertEqual(replay, {"status": "stale"})
        self.assertEqual(self.drive()["completed"], 1)
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.stages, ["Work #1 A1", "Work #1 A2", "Review #1 A2"])
        self.assertEqual(self.ctl.messages, [f"codex/fixture/member{n}" for n in (2, 3, 4)])
        self.assertNotEqual(self.request, self.row("work-1-2")["request"])
        self.assertEqual(self.recover("outcome", self.scope), {"status": "abandoned"})
        self.assertEqual(self.abandons, [self.request])

    def test_prior_scope_never_authorizes_a_second_attempt_or_another_effect(self):
        self.wait_for.add("Work #1 A2")
        self.waiting()
        self.recover("review", effect="start-2", fail=True)
        self.recover("apply", "0" * 64, fail=True)
        self.assertFalse(self.abandons)
        self.recover("apply", self.scope)
        self.held()
        self.ctl.click("reassign", "3 retry")
        second = "work-1-2"
        self.assertEqual(self.drive(5)["pending"], [second])
        current = self.recover("review", effect=second)
        self.assertNotEqual(current["scopeSha256"], self.scope)
        for action in ("apply", "outcome"):
            self.recover(action, self.scope, effect=second, fail=True)
        self.assertEqual(self.recover("outcome", current["scopeSha256"], effect=second), {"status": "pending"})
        self.assertEqual(self.abandons, [self.request])

    def test_guest_attempt_changed_after_review_stops_before_owner_contact(self):
        self.waiting()
        # Simulate a stale guest checkpoint while the operator still has the
        # old assignment and its exact original submitted request.
        with closing(control.OperatorHost(self.ctl.operator, cli="/usr/bin/false")) as host:
            checkpoint = host.state_dir / "checkpoint"
        with closing(sqlite3.connect(checkpoint)) as db, db:
            task = json.loads(db.execute("SELECT data FROM task WHERE number=1").fetchone()[0])
            self.assertEqual(task["ordinal"], 1)
            task["ordinal"] = 2
            db.execute("UPDATE task SET data=? WHERE number=1", (json.dumps(task),))
        calls = self.ctl.calls.copy()
        self.assertEqual(self.recover("apply", self.scope, fail=True), {"error": "changed_assignment"})
        self.assertEqual(self.ctl.calls, calls)

    def test_unknown_submission_never_authorizes_recovery_or_replay(self):
        self.ctl.failure = "send"
        self.drive(5)
        self.assertEqual(self.row()["state"], "unknown")
        self.recover("review", fail=True)
        self.recover("apply", "0" * 64, fail=True)
        self.drive(2)
        self.assertEqual(self.row()["state"], "unknown")
        self.assertEqual(self.ctl.calls.count("send"), 1)
        self.assertFalse(self.abandons)

    def test_result_wins_between_waiting_receipt_and_abandon(self):
        self.waiting()
        self.race = "settled"
        self.assertEqual(self.recover("apply", self.scope), {"status": "confirmed"})
        self.assertEqual(self.recover("outcome", self.scope), {"status": "confirmed"})
        self.assertEqual(self.drive()["completed"], 1)
        self.assertEqual(self.row()["result"], 1)
        self.assertEqual(self.stages, ["Work #1 A1", "Review #1 A1"])
        self.assertEqual(self.abandons, [self.request])

    def test_existing_result_wins_and_reviewer_wait_cannot_be_abandoned_as_work(self):
        self.wait_for.add("Review #1 A1")
        self.waiting()
        self.answers[self.request] = PASSED
        self.assertEqual(self.recover("apply", self.scope), {"status": "confirmed"})
        self.assertEqual(self.drive(5)["pending"], ["review-1-1"])
        self.assertEqual(self.row("review-1-1")["delivery"], "submitted")
        self.recover("review", effect="review-1-1", fail=True)
        self.recover("apply", self.scope, effect="review-1-1", fail=True)
        self.assertFalse(self.abandons)

    def test_unconfirmed_abandon_is_never_replayed_by_the_scheduler(self):
        self.waiting()
        self.race = "unavailable"
        self.recover("apply", self.scope, fail=True)
        self.assertEqual(self.drive(3)["pending"], [WORK])
        self.assertEqual(self.recover("outcome", self.scope), {"status": "pending"})
        self.ctl.click("open", "1")
        self.assertNotIn("reassign", {a["id"] for a in self.ctl.cli("view")["view"]["actions"]})
        self.assertEqual(self.abandons, [self.request])
        self.assertEqual(self.stages, ["Work #1 A1"])

    def test_inactive_ticket_is_not_proof_of_abandonment(self):
        self.waiting()
        self.answers[self.request] = dict(status="closed", active=False, late=1)
        self.recover("apply", self.scope, fail=True)
        self.assertFalse(self.abandons)
        self.assertEqual(self.drive()["held"], [1])
        self.assertNotEqual(self.row()["problem"], "result_abandoned")
        self.ctl.click("open", "1")
        self.assertNotIn("reassign", {a["id"] for a in self.ctl.cli("view")["view"]["actions"]})

    def test_crash_after_owner_commit_and_late_success_still_holds_the_task(self):
        self.waiting()
        self.race = "interrupted"
        with self.assertRaises(Interrupted):
            self.recover("apply", self.scope)
        self.answers[self.request]["late"] = 1
        calls = self.ctl.calls.copy()
        self.assertEqual(self.recover("outcome", self.scope), {"status": "pending"})
        self.assertEqual(self.ctl.calls, calls)
        self.held()
        self.assertEqual(self.recover("outcome", self.scope), {"status": "abandoned"})
        self.assertEqual(self.abandons, [self.request])

    def test_lost_owner_reply_recovers_from_a_receipt_without_a_second_abandon(self):
        self.waiting()
        self.race = "lost"
        self.assertEqual(self.recover("apply", self.scope), {"status": "abandoned"})
        self.assertEqual(self.ctl.calls[-3:], ["receipt", "abandon", "receipt"])
        self.held()
        self.assertEqual(self.abandons, [self.request])

    def test_revocation_fences_an_already_reviewed_scope(self):
        self.waiting()
        self.ctl.cli("revoke")
        calls = self.ctl.calls.copy()
        self.recover("apply", self.scope, fail=True)
        self.assertEqual(self.ctl.calls, calls)
        self.assertFalse(self.abandons)
