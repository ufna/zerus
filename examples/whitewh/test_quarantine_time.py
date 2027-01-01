"""Time can make a suite eligible for review. Only an applied fresh pass releases it."""

from contextlib import redirect_stdout
from dataclasses import replace
import io
import json
from pathlib import Path
import sys
import time
import unittest
from unittest.mock import patch

import runner
from runner import ReviewError
import test_runner
import whitewh


DAY = 86400


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class QuarantineTime(unittest.TestCase):
    def setUp(self):
        case = self.case = test_runner.Runner()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.host, self.fixture = case.host, case.fixture
        self.enterContext(patch.object(self.host, "_worker", self.fixture.worker))
        # Only the measurement clock moves. Installation expiry remains real.
        self.clock = self.enterContext(patch.object(runner, "time", wraps=time))
        self.epoch = int(time.time()) - 10 * DAY
        self.clock.time.return_value = self.epoch
        unit, docs = case.spec["suites"]
        unit["paths"].remove("other/")
        docs["paths"] = ["other/"]
        unit["retries"] = docs["retries"] = 2
        case.spec["cacheSeconds"] = 3600
        case.save()
        self.commands = []
        self.fail_once = None

    def scripted(self, platform, source=None, step=None, artifact=None, **options):
        if step is None:
            return
        name = step.get("name", "build")
        self.commands.append(name)
        if name == self.fail_once:
            self.fail_once = None
            return dict(state="failed", exit=4, durationMs=5), b""
        result = dict(state="passed", exit=0, durationMs=10, stdoutSha256=step.get("stdoutSha256"))
        return result, b"answer=42" if name == "build" else b""

    def flake(self, job, name):
        self.fail_once = name
        with patch.object(runner.sandbox, "execute", self.scripted):
            result = self.case.execute(job)
        self.assertEqual((result["status"], result["receipt"]["verdict"]), ("applied", "fail"))
        self.assertEqual(result["receipt"]["steps"][-1]["state"], "flaky")
        self.assertNotIn("quarantineDays", result["scope"])
        self.commands.clear()
        return result

    def next_job(self, days=1):
        ticket = self.fixture.advance("build")["ticket"]
        return replace(self.case.job, ticket=ticket, base=None, full=True, quarantine_days=days)

    def test_explicit_local_full_commit_and_active_hold_required(self):
        full = replace(self.case.job, base=None, full=True, quarantine_days=1)
        for days in (0, 3651, True, 0.1, "7"):
            with self.subTest(days=days), self.assertRaisesRegex(ReviewError, "invalid_quarantine_days"):
                self.case.plan(replace(full, quarantine_days=days))
        with self.assertRaisesRegex(ReviewError, "invalid_quarantine_days"):
            self.case.plan(replace(full, recheck=True))
        with self.assertRaisesRegex(ReviewError, "invalid_quarantine_days"):
            runner._prepare(self.host, full, remote=True)
        for job in (replace(self.case.job, quarantine_days=1), replace(full, files=("src/input.txt",))):
            with self.assertRaisesRegex(ReviewError, "recheck_needs_full_commit"):
                self.case.plan(job)
        with self.assertRaisesRegex(ReviewError, "nothing_quarantined"):
            self.case.plan(full)
        self.assertFalse(self.host._has("whitewh_runs"))

    def test_age_boundary_scope_and_clock_recheck_before_admission(self):
        original = self.flake(self.case.job, "unit")
        timed = self.next_job()
        due = self.epoch + DAY
        self.clock.time.return_value = due - 1
        with self.assertRaisesRegex(ReviewError, "quarantine_not_due"):
            self.case.plan(timed)
        self.clock.time.return_value = due
        before = self.host.db.total_changes
        with patch.object(runner.sandbox, "execute", side_effect=AssertionError):
            plan = self.case.plan(timed)
            self.assertEqual(self.host.db.total_changes, before)
            scope = plan["scope"]
            self.assertEqual(scope["recheckAfter"], {"unit": due})
            self.assertEqual(scope["quarantineDays"], 1)
            self.assertEqual(scope["quarantine"]["unit"], dict(
                ticket=self.case.ticket, evidenceSha256=original["evidenceSha256"]))
            self.assertTrue(scope["full"] and scope["fresh"] and scope["recheck"])
            self.assertFalse(scope["reuse"] or scope["buildReuse"] or any(s["retries"] for s in scope["steps"]))
            self.clock.time.return_value += DAY
            self.assertEqual(self.case.plan(timed), plan)
            with self.assertRaisesRegex(ReviewError, "suite_quarantined"):
                self.case.plan(replace(timed, quarantine_days=None))
            for other in (replace(timed, quarantine_days=2), replace(timed, quarantine_days=None, recheck=True)):
                with self.assertRaisesRegex(ReviewError, "different_proposal"):
                    self.case.execute(other, plan)

        def rewind():
            self.clock.time.return_value = due - 1

        with patch.object(runner.sandbox, "execute", self.scripted), self.assertRaisesRegex(
                ReviewError, "quarantine_not_due"):
            runner.run(self.host, timed, plan["scopeSha256"], authorize=rewind)
        self.assertFalse(self.commands)
        self.assertEqual(runner.status(self.case.root, timed.ticket), {"status": "missing"})
        self.assertIn("unit", runner.diagnostics(self.case.root, self.case.ticket)["held"])

    def test_mixed_ages_wait_for_last_hold_and_failure_does_not_retry_or_reset(self):
        self.flake(self.case.job, "unit")
        second = self.next_job()
        self.clock.time.return_value += DAY
        # An unrelated suite can still run independently and establish another hold.
        path = self.case.repo / "other/half.txt"
        path.write_text("updated guide")
        docs = replace(self.case.job, ticket=second.ticket, base=self.case.head, files=("other/half.txt",))
        self.flake(docs, "docs")
        path.write_text("finished")
        self.fixture.advance("blocked")
        for action, value in (("open", "1"), ("retry", "Inspect both failures"), ("home", None)):
            event = dict(test_runner.PAGE, request=test_runner.token(), id=action,
                         revision=whitewh.view(self.fixture.path, test_runner.PAGE)["revision"])
            if value:
                event["value"] = value
            self.assertEqual(whitewh.command(self.fixture.path, event), {"status": "applied"})
        timed = self.next_job()
        with self.assertRaisesRegex(ReviewError, "quarantine_not_due"):
            self.case.plan(timed)
        self.clock.time.return_value += DAY
        plan = self.case.plan(timed)
        self.assertEqual(plan["scope"]["recheckAfter"], {"unit": self.epoch + DAY, "docs": self.epoch + 2 * DAY})
        self.fail_once = "docs"
        with patch.object(runner.sandbox, "execute", self.scripted):
            failed = self.case.execute(timed, plan)
        self.assertEqual(self.commands, ["build", "unit", "docs"])
        self.assertEqual(failed["receipt"]["verdict"], "fail")
        self.assertEqual(runner.diagnostics(self.case.root, timed.ticket)["held"], plan["scope"]["quarantine"])
        with self.host._lock(), self.assertRaisesRegex(ReviewError, "no_applied_pass"):
            runner.verified(self.host, timed.ticket)

    def test_tampering_with_original_measurement_time_cannot_age_a_hold(self):
        flaky = self.flake(self.case.job, "unit")
        timed = self.next_job()
        self.clock.time.return_value += DAY
        plan = self.case.plan(timed)

        def change_time():
            earlier = dict(flaky["receipt"], measuredAt=self.epoch - DAY)
            with self.host.db:
                self.host.db.execute("UPDATE whitewh_receipts SET receipt=? WHERE ticket=?",
                                     (runner.canonical(earlier), self.case.ticket))

        with patch.object(runner.sandbox, "execute", self.scripted), self.assertRaisesRegex(
                ReviewError, "changed_receipt"):
            runner.run(self.host, timed, plan["scopeSha256"], authorize=change_time)
        self.assertFalse(self.commands)
        self.assertEqual(runner.status(self.case.root, timed.ticket), {"status": "missing"})

    @test_runner.isolated
    def test_real_full_recheck_applied_only_after_original_notification_recovers(self):
        self.flake(self.case.job, "unit")
        timed = self.next_job(days=7)
        self.clock.time.return_value += 7 * DAY
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(runner.main(["plan", "--operator", str(self.case.root), "--ticket", timed.ticket,
                                          "--repo", str(timed.repo), "--recipe", str(timed.recipe),
                                          "--head", timed.head, "--full", "--quarantine-days", "7"]), 0)
        plan = json.loads(output.getvalue())
        self.assertEqual(plan, self.case.plan(timed))
        invoke = self.fixture.invoke

        def lose(*args):
            invoke(*args)
            raise test_runner.fixtures.LostReply()

        with patch.object(self.fixture, "invoke", lose), self.assertRaises(test_runner.fixtures.LostReply):
            self.case.execute(timed, plan)
        report = runner.diagnostics(self.case.root, timed.ticket)
        self.assertEqual(report["status"], "unknown")
        self.assertEqual(report["held"], plan["scope"]["quarantine"])
        self.assertEqual(report["recheckAfter"], plan["scope"]["recheckAfter"])
        self.assertEqual([s["state"] for s in report["steps"]], ["passed"] * 3)
        self.clock.time.return_value = self.epoch
        with patch.object(runner.sandbox, "execute", side_effect=AssertionError):
            self.assertEqual(runner.recover(self.host, timed.ticket)["status"], "applied")
            with self.host._lock():
                self.assertTrue(runner.verified(self.host, timed.ticket)["full"])
            self.assertEqual(runner.diagnostics(self.case.root, self.case.ticket)["clearedBy"],
                             {"unit": timed.ticket})


if __name__ == "__main__":
    unittest.main()
