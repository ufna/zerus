"""Verify commit handoff through real operator, Git and guest calls. Only the owner is scripted."""

import json
import os
from pathlib import Path
import re
import sys
import unittest
from unittest.mock import patch

import test_branch_flow as flow
from checkouts import control, git


class Interrupted(Exception):
    pass


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and Path("/usr/bin/git").is_file(), "Linux Git and opted-in Bubblewrap worker required")
class CommitFlow(unittest.TestCase):
    def install(self, *, count=1, pin=True, correction=False, skip=None, empty=None, dirty=False,
                pipeline="code", first_title="Commit fix 1"):
        team = self.team = flow.BranchFlow()
        self.addCleanup(team.doCleanups)
        self.parallel = count > 1
        self.correction, self.skip, self.empty, self.dirty = correction, skip, empty, dirty
        self.heads, self.prompts, self.current, self.receipts = {}, {}, {}, {}
        branches = team.branches

        def policy(action, *args):
            if not pin or action not in ("plan", "enable"):
                return branches(action, *args)
            result = branches(action, *args, "--pin-reviews")
            if action == "plan":
                self.assertNotEqual(result["scopeSha256"], branches(action, *args)["scopeSha256"])
            return result

        # Keep the existing mixed batch, activation and owner. Supply independent
        # code tasks instead of the fixture's sequential documentation tasks.
        with patch.object(team, "branches", policy), patch.object(team, "owner", self.owner):
            with patch.object(team, "click"):
                team.setUp()
        team.deliver = self.deliver
        self.base = team.batch.head
        for n in range(1, count + 1):
            team.click("add", first_title if n == 1 else f"Commit fix {n}")
            team.click("open", str(n))
            team.click("assign", "2")
            team.click("pipeline", pipeline)
            team.click("home")
        team.click("approve")

    def owner(self, argv, stdin):
        response = flow.BranchFlow.owner(self.team, argv, stdin)
        if argv[1:3] != ["extension", "provider"] or argv[3] not in ("send", "receipt"):
            return response
        body = json.loads(stdin)
        stage = self.team.sent[body["request"]]
        if argv[3] == "send":
            self.assertNotIn(stage, self.prompts)
            prompt = json.loads(body["wire"])["text"].split("\n\nZerus result ticket ", 1)[0]
            self.assertLessEqual(len(prompt.encode()), 256)
            self.prompts[stage] = prompt
            self.current[stage] = flow.ref(self.team.worker, "rev-parse", "HEAD")
            return response
        if self.parallel and stage == "Review #1 A1" and (2, 1) not in self.heads:
            return control.encode(dict(status="waiting", active=True))
        if self.dirty and stage == "Work #1 A1":
            (self.team.worker / "sum.c").write_text("uncommitted after the reply")
        value = 0 if self.correction and stage == "Review #1 A1" else 1
        self.receipts.setdefault(stage, []).append(body["request"])
        return control.encode(dict(status="confirmed", active=True, value=value))

    def deliver(self, folder, stage):
        if not stage.startswith("Work "):
            self.assertEqual(folder, self.team.batch.repo)
            return
        self.assertEqual(folder, self.team.worker)
        task, attempt = map(int, re.fullmatch(r"Work #(\d+) A(\d+)", stage).groups())
        self.assertEqual(flow.ref(folder, "symbolic-ref", "HEAD"), f"{flow.START}-task-{task}")
        parent = self.heads[task, attempt - 1] if attempt > 1 else self.base
        self.assertEqual(flow.ref(folder, "rev-parse", "HEAD"), parent)
        if stage == self.skip:
            return
        if stage == self.empty:
            git(folder, "commit", "--allow-empty", "-m", stage)
        else:
            (folder / "sum.c").write_text(f"/* {stage} */\n")
            git(folder, "commit", "-am", stage)
        self.heads[task, attempt] = flow.ref(folder, "rev-parse", "HEAD")

    def finish(self, status="done"):
        report = self.team.control("watch", "--seconds", "40", "--until-done")
        self.assertEqual(report["status"], status)
        return report

    def evidence(self, task=1, attempt=1, *, checks=("Review", "Test", "Lead")):
        work = f"work-{task}-{attempt}"
        rows = self.team.branches("status")["commits"]
        row, = [r for r in rows if r["work"] == work]
        head = self.heads[task, attempt]
        self.assertEqual((row["base"], row["head"], row["slot"], row["task"], row["attempt"]),
                         (self.base, head, 2, task, attempt))
        for stage in checks:
            text = self.prompts[f"{stage} #{task} A{attempt}"]
            self.assertIn(f"{self.base}..{head}", text)
            self.assertCountEqual(re.findall(r"\b[0-9a-f]{40,64}\b", text), [self.base, head])

    def missing(self, attempt):
        self.assertEqual(self.finish("blocked")["held"], [1])
        rows = self.team.branches("status")["commits"]
        self.assertEqual((rows[-1]["work"], rows[-1]["head"]), (f"work-1-{attempt}", None))
        self.team.click("open", "1")
        self.assertIn("No verified commit", str(self.team.control("view")["view"]))
        audit = self.team.control("audit")["rows"]
        self.assertEqual(audit[-1]["id"], f"work-1-{attempt}")
        self.assertNotIn(f"Review #1 A{attempt}", self.prompts)

    def test_another_task_on_the_same_worker_cannot_retarget_pending_checks(self):
        self.install(count=2)
        self.assertEqual(self.finish()["completed"], 2)
        self.assertEqual(self.current["Test #1 A1"], self.heads[2, 1])
        self.assertNotEqual(self.heads[1, 1], self.heads[2, 1])
        self.evidence(1)
        self.evidence(2)

    def test_review_return_pins_a_new_commit_on_the_same_worker(self):
        self.install(correction=True)
        self.assertEqual(self.finish()["returns"], 1)
        self.assertEqual(self.team.messages, [(2, "Work #1 A1"), (4, "Review #1 A1"), (2, "Work #1 A2"),
                                              (4, "Review #1 A2"), (3, "Test #1 A2"), (1, "Lead #1 A2")])
        self.assertNotEqual(self.heads[1, 1], self.heads[1, 2])
        self.evidence(attempt=1, checks=("Review",))
        self.evidence(attempt=2)

    def test_previous_commit_is_not_a_correction(self):
        self.install(correction=True, skip="Work #1 A2")
        self.missing(2)
        self.evidence(attempt=1, checks=("Review",))

    def test_dirty_tracked_file_at_confirmation_stops_before_review(self):
        self.install(dirty=True)
        self.missing(1)
        self.assertEqual((self.team.worker / "sum.c").read_text(), "uncommitted after the reply")

    def test_base_without_a_commit_is_not_a_delivery(self):
        self.install(skip="Work #1 A1")
        self.missing(1)

    def test_pinned_work_retry_on_shared_slot_is_refused_before_a_new_ticket(self):
        self.install(pipeline="docs", skip="Work #1 A1")
        self.missing(1)
        tickets = self.team.tickets.copy()
        self.team.click("assign", "3")
        self.team.click("retry", "Commit the fix")
        self.assertEqual(self.finish("blocked")["held"], [1])
        refused, = [r for r in self.team.control("audit")["rows"] if r["id"] == "work-1-2"]
        self.assertEqual((refused["state"], refused["problem"]), ("refused", "branch_pin_required"))
        self.assertNotIn(refused["request"], self.team.tickets)
        self.assertEqual(self.team.tickets, tickets)
        self.assertEqual(self.team.messages, [(2, "Work #1 A1")])
        self.assertNotIn("Work #1 A2", self.prompts)

    def test_oversized_review_holds_only_that_task_before_any_work_ticket_or_checkout(self):
        long_title = "Commit a fix for adding and subtracting temperatures near freezing on sensor channel 1"
        self.install(count=2, first_title=long_title)
        report = self.finish("blocked")
        self.assertEqual((report["held"], report["completed"]), ([1], 1))
        refused, = [r for r in self.team.control("audit")["rows"] if r["id"] == "work-1-1"]
        self.assertEqual((refused["state"], refused["problem"]), ("refused", "branch_commit_text_limit"))
        self.assertNotIn(refused["request"], self.team.tickets)
        self.assertNotIn("Work #1 A1", self.prompts)
        status = self.team.branches("status")
        self.assertEqual([r["task"] for r in status["switches"]], [2])
        self.assertEqual([r["work"] for r in status["commits"]], ["work-2-1"])
        self.evidence(2)

    def test_empty_commit_above_base_is_not_a_delivery(self):
        self.install(empty="Work #1 A1")
        self.missing(1)
        self.assertNotEqual(self.base, self.heads[1, 1])

    def test_new_commit_with_the_returned_tree_is_not_a_correction(self):
        self.install(correction=True, empty="Work #1 A2")
        self.missing(2)
        self.assertNotEqual(self.heads[1, 1], self.heads[1, 2])
        self.evidence(attempt=1, checks=("Review",))

    def test_ordinary_branch_switching_still_allows_work_without_a_commit(self):
        self.install(pin=False, skip="Work #1 A1")
        self.assertEqual(self.finish()["completed"], 1)
        self.assertNotIn(self.base, self.prompts["Review #1 A1"])

    def move_tip(self):
        self.assertEqual(self.team.messages, [(2, "Work #1 A1")])
        (self.team.worker / "sum.c").write_text("later change")
        git(self.team.worker, "commit", "-am", "Move the branch before recovery")

    def restart_after_moving_tip(self):
        self.evidence(checks=())
        self.move_tip()
        self.assertEqual(self.finish()["completed"], 1)
        self.assertNotEqual(self.current["Review #1 A1"], self.heads[1, 1])
        self.evidence()
        row, = self.team.branches("status")["commits"]
        self.assertEqual(row["applied"], 1)

    def interrupt_publication(self, *, missing):
        self.install(skip="Work #1 A1" if missing else None)
        sdk = control.session_host.Host
        record = sdk._record

        def interrupted(host, row, state, **values):
            if row["id"] == "work-1-1" and values.get("result") == 1:
                raise Interrupted
            return record(host, row, state, **values)

        with patch.object(sdk, "_record", interrupted), self.assertRaises(Interrupted):
            self.team.control("run", "--steps", "16")
        captured, = self.team.branches("status")["commits"]
        self.assertEqual((captured["head"], captured["applied"]), (self.heads.get((1, 1)), 0))
        effect = self.team.control("audit")["rows"][-1]
        self.assertEqual((effect["id"], effect["result"]), ("work-1-1", None))
        if missing:
            self.move_tip()
            self.missing(1)
        else:
            self.restart_after_moving_tip()
        self.assertEqual(self.receipts["Work #1 A1"], [effect["request"]] * 2)

    def test_receipt_recovery_after_capture_does_not_replace_the_original_head(self):
        self.interrupt_publication(missing=False)

    def test_receipt_recovery_after_missing_capture_cannot_accept_a_later_commit(self):
        self.interrupt_publication(missing=True)

    def test_restart_after_recording_the_result_keeps_the_old_commit(self):
        self.install()
        step = control.OperatorHost.step

        def interrupted(host):
            if "Work #1 A1" in self.receipts:
                raise Interrupted
            return step(host)

        with patch.object(control.OperatorHost, "step", interrupted), self.assertRaises(Interrupted):
            self.team.control("run", "--steps", "16")
        self.restart_after_moving_tip()

    def interrupt_notice(self, *, delivered):
        self.install()
        worker = control.session_host.channel.Worker
        invoke = worker.invoke
        notices, outcomes = [], []

        def interrupted(instance, host, method, event):
            if method == "notify":
                notices.append(event)
                if len(notices) == 1:
                    if delivered:
                        self.assertEqual(invoke(instance, host, method, event), {"status": "applied"})
                    raise Interrupted
                self.assertIn("absent", outcomes)
            reply = invoke(instance, host, method, event)
            if method == "outcome" and notices and event["request"] == notices[0]["request"]:
                outcomes.append(reply["status"])
            return reply

        with patch.object(worker, "invoke", interrupted):
            with self.assertRaises(Interrupted):
                self.team.control("run", "--steps", "16")
            self.assertTrue(self.team.control("status")["unresolved"])
            self.restart_after_moving_tip()
        self.assertFalse(self.team.control("status")["unresolved"])
        if delivered:
            self.assertIn("applied", outcomes)
            self.assertEqual(len(notices), 1)
        else:
            lost, replacement = notices
            self.assertNotEqual(lost["request"], replacement["request"])
            self.assertEqual(lost["value"], replacement["value"])

    def test_interruption_before_guest_invocation_requires_proof_of_absence(self):
        self.interrupt_notice(delivered=False)

    def test_lost_reply_to_commit_notice_reads_the_original_outcome_without_replay(self):
        self.interrupt_notice(delivered=True)
