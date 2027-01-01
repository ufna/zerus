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


class ExitEvidence(unittest.TestCase):
    def test_only_exact_supervisor_failure_without_conflicting_observations(self):
        origin = dict(name="codex/kit/check", launch_id=test_control.ident(), session_id=test_control.ident(),
                      run_id=test_control.ident(), conversation_id=test_control.ident())
        jobs = dict(live_count=0, active_count=0, unknown_count=0, complete=False, items=[], notes=[], sampled_at=4)
        snap = dict(origin, tracked=True, agent="codex", runtime_state="stopped", process_state="exited",
                    activity="busy", phase="working", pending_questions=[], pending_questions_complete=True,
                    completion_source="supervisor", completion_reason="unconfirmed_exit", exited_at=3.0,
                    exit_code=7, termination_signal=None, subagent_active_count=0, process_work=dict(count=None),
                    processes=jobs)
        self.assertTrue(recovery.broken_run(origin, snap))
        fault = dict(snap, completion_reason="signal", exit_code=None, termination_signal=11)
        self.assertTrue(recovery.broken_run(origin, fault))
        self.assertFalse(recovery.broken_run(origin, dict(fault, termination_signal=15)))
        self.assertTrue(recovery.broken_run(origin, dict(snap, processes=dict(jobs, items=[dict(status="completed")]))))
        for key in (*origin, "exit_code", "termination_signal", "processes", "runtime_state", "process_state",
                    "subagent_active_count", "pending_questions_complete", "process_work"):
            with self.subTest(missing=key):
                self.assertFalse(recovery.broken_run(origin, {k: v for k, v in snap.items() if k != key}))
        for changes in (dict(state="archived"), dict(archive_id="older"), dict(activity="background"),
                        dict(phase="approval"), dict(pending_questions_error="incomplete"),
                        dict(process_work=dict(count=1)), dict(subagent_active_count=1), dict(exit_code=True),
                        dict(completion_reason="signal"), dict(exited_at=float("nan")), dict(exit_code=0),
                        dict(termination_signal=11), dict(exit_code=143), dict(agent="claude")):
            with self.subTest(changes=changes):
                self.assertFalse(recovery.broken_run(origin, dict(snap, **changes)))
        for change in (dict(active_count=1), dict(live_count=False), dict(unknown_count=1),
                       dict(items=[dict(status="running")]), dict(notes=["history unavailable"]),
                       dict(sampled_at=2), dict(complete=None), dict(items=None)):
            with self.subTest(change=change):
                self.assertFalse(recovery.broken_run(origin, dict(snap, processes=dict(jobs, **change))))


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
        if self._testMethodName.startswith("test_automatic_"):
            ctl.click("open", "1")
            ctl.click("settings")
            ctl.click("routing")
            ctl.click("standby", "3 read")
            ctl.click("home")
        ctl.click("approve")

    def owner(self, argv, stdin):
        ctl = self.ctl
        if argv[3:4] == ["inspect"] and "--skip-processes" not in argv and hasattr(self, "exit_snapshot") and argv[4] == self.exit_snapshot["name"]:
            return control.encode(self.exit_snapshot)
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

    def exit(self):
        return dict(self.ctl.origins["codex/fixture/member2"], tracked=True, agent="codex",
                    runtime_state="stopped", process_state="exited", completion_source="supervisor",
                    completion_reason="unconfirmed_exit", exited_at=time.time(), exit_code=1,
                    termination_signal=None, activity="busy", phase="working", subagent_active_count=0,
                    pending_questions=[], pending_questions_complete=True, process_work=dict(count=None),
                    processes=dict(live_count=0, active_count=0, unknown_count=0, complete=False,
                                   sampled_at=time.time(), notes=[], items=[]))

    def test_automatic_read_only_failover_during_an_independent_build(self):
        self.waiting()
        for action, value in (("phases", None), ("extend", "Package"), ("phases", None),
                              ("barrier", None), ("home", None), ("add", "Prepare package"),
                              ("open", "2"), ("pipeline", "release"), ("home", None), ("approve", None)):
            self.ctl.click(action, value)
        report = self.drive()
        self.assertEqual((report["gate"], report["pending"]), ("build", [WORK]))
        self.exit_snapshot = self.exit()
        end = self.drive()
        self.assertEqual((end["status"], end["build_task"], end["completed"]), ("build", 2, 1))
        self.assertEqual(self.abandons, [self.request])
        self.assertEqual(self.stages.count("Work #1 A2"), 1)
        self.assertEqual(self.stages.count("Review #1 A2"), 1)

    def test_automatic_recovery_is_scoped_and_preserves_review(self):
        self.waiting()
        self.assertIn("Read only.", self.review["scope"]["text"])
        snap = self.exit()
        for change in (dict(runtime_state="live"), dict(exit_code=0), dict(activity="background"),
                       dict(run_id=test_control.ident()), dict(pending_questions=[1]),
                       dict(completion_source=None), dict(completion_reason="pause"),
                       dict(processes=dict(snap["processes"], unknown_count=1))):
            self.exit_snapshot = dict(snap, **change)
            self.assertEqual(self.drive(1)["pending"], [WORK])
            self.assertFalse(self.abandons)
        self.exit_snapshot = snap
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.abandons, [self.request])
        self.assertEqual(self.stages, ["Work #1 A1", "Work #1 A2", "Review #1 A2"])
        self.assertEqual(self.ctl.messages, [f"codex/fixture/member{n}" for n in (2, 3, 4)])
        self.assertNotEqual(self.request, self.row("work-1-2")["request"])
        self.assertEqual(self.recover("outcome", self.scope), {"status": "abandoned"})

    def test_automatic_result_winning_race_prevents_reassignment(self):
        self.waiting()
        self.race = "settled"
        self.exit_snapshot = self.exit()
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.stages, ["Work #1 A1", "Review #1 A1"])
        self.assertEqual(self.recover("outcome", self.scope), {"status": "confirmed"})

    def test_automatic_closure_never_repeats_after_loss(self):
        self.waiting()
        self.race = "unavailable"
        self.exit_snapshot = self.exit()
        with patch.object(time, "sleep"):
            self.ctl.cli("run", "--steps", 1, fail=True)
        self.assertEqual(self.drive(2)["pending"], [WORK])
        self.assertEqual(self.abandons, [self.request])
        self.answers[self.request] = dict(status="abandoned", active=False, late=None)
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.abandons, [self.request])
        self.assertEqual(self.stages.count("Work #1 A1"), 1)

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
