"""Exercise lost switch replies and the independent review boundary with disposable checkouts."""

from contextlib import closing
import json
import os
from pathlib import Path
import signal
import sqlite3
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import branches
import auto
import test_branch_flow as flow
import test_checkouts
from checkouts import control, git


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Review(unittest.TestCase):
    def setUp(self):
        batch = self.batch = test_checkouts.Checkouts()
        self.addCleanup(batch.doCleanups)
        batch.setUp()
        batch.mixed()
        del batch.data["slots"][1]["task"]
        batch.spec.write_bytes(control.encode(batch.data))
        batch.call("install", batch.create())
        self.worker = batch.root / "sample-slot-2"
        self.path = batch.root / ".whitewh-sample.batch"
        self.plan = self.review()
        self.scope = self.plan["scopeSha256"]

    def review(self, *seats, scope=None):
        options = ["plan"] if scope is None else ["enable", "--scope", scope]
        for seat in seats or (2,):
            options.extend(["--slot", str(seat)])
        return branches.execute(branches.parse([*options, "--operator", str(self.batch.operator),
                                                "--batch", str(self.path)]))

    def test_only_approved_dedicated_slots_and_generation(self):
        for args in [(1,), (2, 2), (3,), (4,), (0,), (5,)]:
            with self.assertRaises(control.Refused):
                self.review(*args)
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.review(scope="0" * 64)
        self.assertEqual(self.review(), self.plan)
        self.assertEqual(self.review(scope=self.scope)["status"], "enabled")
        with self.assertRaisesRegex(control.Refused, "before_first_launch_only"):
            self.review()
        with closing(control.session_host.Host(self.batch.operator, cli="/usr/bin/false")) as host:
            row = branches.operator(host)
            self.assertEqual(row["scope_sha"], self.plan["scope"]["sessionScope"])
            with host.db:
                host.db.execute("DROP TABLE whitewh_branches")
            with self.assertRaisesRegex(control.Refused, "changed_installation"):
                branches.operator(host)

    def test_branch_taken_since_review(self):
        git(self.worker, "branch", "whitewh/sample-slot-2-task-42")
        with self.assertRaisesRegex(control.Refused, "occupied_branch"):
            self.review(scope=self.scope)

    def test_baseline_and_branch_cannot_cover_the_same_directory(self):
        self.review(scope=self.scope)
        with closing(control.session_host.Host(self.batch.operator, cli="/usr/bin/false")) as host:
            auto.fixed_checkout(host, SimpleNamespace(repo=str(self.batch.repo)))
            args = SimpleNamespace(repo=str(self.worker), operator=str(self.batch.operator), task=1,
                                   attempt=1, scope="b" * 64, path=["sum.c"], prior=["initial.c"])
            with self.assertRaisesRegex(control.Refused, "shared_baseline_requires_fixed_branch"):
                auto.attach(args, host.generation)
            self.assertFalse(host._has("notifications"))

    def test_prior_notice_blocks_policy_before_any_git_operation(self):
        with closing(control.session_host.Host(self.batch.operator, cli="/usr/bin/false")) as host:
            with host.db:
                host.db.execute("CREATE TABLE notifications(request TEXT PRIMARY KEY, activation TEXT, status TEXT)")
                host.db.execute("INSERT INTO notifications VALUES('first', ?, 'applied')", (host.generation,))
        with self.assertRaisesRegex(control.Refused, "before_first_launch_only"):
            self.review(scope=self.scope)

    def test_original_ready_receipt_must_still_match(self):
        path = self.path.with_suffix(".ready")
        data = json.loads(path.read_bytes())
        data["pins"][1]["directory"][1] += 1
        path.write_bytes(control.encode(data))
        with self.assertRaisesRegex(control.Refused, "changed_checkout"):
            self.review(scope=self.scope)


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and Path("/usr/bin/git").is_file(), "Linux Git and opted-in Bubblewrap worker required")
class Recovery(unittest.TestCase):
    def setUp(self):
        self.f = flow.BranchFlow()
        self.addCleanup(self.f.doCleanups)
        self.f.setUp()
        for _ in range(5):
            self.f.control("run")
            if self.f.control("audit")["rows"][-1]["id"] == "work-1-1":
                break
        row = self.f.control("audit")["rows"][-1]
        self.assertEqual((row["id"], row["state"]), ("work-1-1", "reserved"))
        self.request = row["request"]
        self.args = ["confirm", "--scope", self.f.pin, "--effect", row["id"]]

    def kill_controller(self, after):
        # Only the disposable child's coordinator dies. A SIGKILL must
        # bypass rollback handlers and leave the admission readable.
        pid = os.fork()
        if pid == 0:
            try:
                switch = branches.branch_git.switch

                def once(*args, **kwargs):
                    if after:
                        switch(*args, **kwargs)
                    os.kill(os.getpid(), signal.SIGKILL)

                with patch.object(branches.branch_git, "switch", once):
                    self.f.control("run")
            finally:
                os._exit(10)
        _, status = os.waitpid(pid, 0)
        self.assertEqual(os.waitstatus_to_exitcode(status), -signal.SIGKILL)
        self.assertEqual(self.f.branches("status")["status"], "unknown")
        with patch.object(branches.branch_git, "switch") as retry:
            with self.assertRaisesRegex(control.Refused, "inspect_unconfirmed_switch"):
                self.f.control("run")
            retry.assert_not_called()
        self.assertNotIn(self.request, self.f.tickets)
        self.assertEqual(self.f.control("audit")["rows"][-1]["state"], "reserved")

    def test_crash_before_switch_never_retries(self):
        self.kill_controller(False)
        with self.assertRaisesRegex(branches.ReviewError, "unconfirmed_switch"):
            self.f.branches(*self.args)
        self.assertEqual(flow.ref(self.f.worker, "symbolic-ref", "HEAD"), flow.START)

    def test_crash_after_switch_requires_original_clean_landing(self):
        self.kill_controller(True)
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.f.branches(*self.args, "--scope", "0" * 64)
        self.f.blocker.write_text("present")
        with self.assertRaises(branches.ReviewError):
            self.f.branches(*self.args)
        self.f.blocker.unlink()
        self.assertEqual(self.f.branches(*self.args)["status"], "confirmed")
        self.assertEqual(self.f.branches(*self.args)["status"], "confirmed")
        self.assertNotIn(self.request, self.f.tickets)
        self.f.assert_complete(self.f.control("run", "--steps", "32"))
        self.assertEqual(self.f.sent[self.request], "Work #1 A1")

    def test_unrelated_branch_created_after_enable_is_never_used(self):
        target = flow.START + "-task-1"
        git(self.f.worker, "update-ref", target, self.f.batch.head)
        with self.assertRaisesRegex(control.Refused, "changed_task_branch"):
            self.f.control("run")
        self.assertEqual(self.f.branches("status")["switches"], [])
        self.assertEqual(flow.ref(self.f.worker, "symbolic-ref", "HEAD"), flow.START)
        self.assertNotIn(self.request, self.f.tickets)

    def test_close_fences_the_send_during_an_admitted_switch(self):
        switch = branches.branch_git.switch

        def closing_while_busy(*args, **kwargs):
            with closing(sqlite3.connect(self.f.batch.operator / "operator.db", timeout=0)) as db, db:
                db.execute("UPDATE installation SET state='closing'")
            return switch(*args, **kwargs)

        with patch.object(branches.branch_git, "switch", closing_while_busy):
            with self.assertRaisesRegex(control.Refused, "inactive"):
                self.f.control("run")
        self.assertNotIn(self.request, self.f.tickets)
        self.assertIsNotNone(self.f.branches("status")["switches"][0]["confirmed"])
        self.assertEqual(self.f.control("audit")["rows"][-1]["state"], "reserved")

    def test_owner_busy_after_switch_cannot_redirect_the_first_work(self):
        with patch.object(control.session_host.Host, "_send", return_value=None):
            self.f.control("run")
        self.assertEqual(len(self.f.branches("status")["switches"]), 1)
        self.f.blocker.write_text("changed after switch")
        with self.assertRaisesRegex(control.Refused, "changed_landing"):
            self.f.control("run")
        self.assertNotIn(self.request, self.f.tickets)
        self.f.blocker.unlink()
        git(self.f.worker, "commit", "--allow-empty", "-m", "Unapproved change")
        with self.assertRaisesRegex(control.Refused, "changed_landing"):
            self.f.control("run")
        self.assertNotIn(self.request, self.f.tickets)
