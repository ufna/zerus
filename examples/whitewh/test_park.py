"""Task waits use ordinary signed-in members, never a polling agent."""
import json
import unittest
from unittest.mock import patch

import integration
import test_whitewh as base
import whitewh as w


class Parking(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.click, self.owner = self.app.click, self.app.owner

    def prepare(self, count=1, output=False):
        c = self.click
        for i in range(1, count + 1):
            c("add", f"Check file {i}")
            c("open", str(i))
            c("assign", "2")
            c("pipeline", "docs")
            if output:
                c("settings")
                c("output", "guide")
            c("home")
        c("approve")
        c("open", "1")

    def task(self, n=1):
        with w.store(self.app.path) as db:
            return w.Project(db).tasks[n]

    def test_external_wait_releases_slot_and_restarts_same_attempt(self):
        self.prepare(2)
        self.click("defer", "external QA")
        self.assertNotIn("assign", self.app.offers())
        self.owner.votes["work-1-1"] = 6
        self.click("home")
        report = self.app.state("parked")
        self.assertEqual((report["completed"], report["parked"]), (1, [1]))
        self.assertEqual(self.task(2)["state"], "accepted")
        wait = self.task()["park"]
        self.assertNotIn(wait["token"], json.dumps([self.app.view(), report, self.owner.requests]))
        self.assertIn("6 wait for QA", self.owner.requests["work-1-1"]["text"])
        self.assertEqual(self.app.sql("SELECT state FROM attempt WHERE task=1"), [("parked",)])
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(401,)])
        for a, b in ((1, 2), (2, 1)):
            w.migrate(self.app.path, {"from": a, "to": b})
            self.assertEqual(self.app.sql("PRAGMA user_version"), [(400 + b,)])
        self.click("pause")
        msg = dict(request=base.token(), value=f"condition {wait['token']} {w.now() + 60} met")
        expired = dict(request=base.token(), value=f"condition {wait['token']} {w.now()} met")
        self.assertEqual(w.notify(self.app.path, expired)["status"], "stale")
        for _ in range(2):
            self.assertEqual(w.notify(self.app.path, msg)["status"], "applied")
        self.assertEqual(w.notify(self.app.path, dict(msg, request=base.token()))["status"], "stale")
        self.assertEqual(w.notify(self.app.path, dict(msg, value=msg["value"] + "X"))["status"], "refused")
        self.assertEqual(self.app.step()["status"], "paused")
        self.assertNotIn("work-1-1-resume", self.owner.requests)
        self.click("resume")
        self.owner.after = "work-1-1-resume"
        with self.assertRaises(base.LostReply):
            self.app.step()
        self.app.state("done")
        self.assertEqual(self.app.sql("SELECT ordinal,slot,state FROM attempt WHERE task=1"), [(1, 2, "accepted")])
        first, second = [self.owner.requests[k] for k in ("work-1-1", "work-1-1-resume")]
        self.assertEqual(first["session"], second["session"])
        self.assertIn("Resume.", second["text"])
        self.assertNotIn("6 wait", second["text"])
        self.assertEqual(len([s for s in self.owner.requests if s.startswith("work-1")]), 2)

    def test_time_releases_only_after_deadline_and_retains_output(self):
        self.prepare(2, output=True)
        self.owner.votes["work-1-1"] = 6
        with patch.object(w, "now", return_value=200):
            self.click("defer", "after 60")
            parked = self.app.state("parked")
            self.assertEqual(parked["wake"], 260)
        with patch.object(w, "now", return_value=259):
            self.assertEqual(self.app.step()["status"], "parked")
        self.assertNotIn("work-2-1", self.owner.requests)
        with patch.object(w, "now", return_value=260):
            self.app.state("done")
        self.assertLess(list(self.owner.requests).index("review-1-1"),
                        list(self.owner.requests).index("work-2-1"))

    def test_wait_before_work_takes_no_lock_and_does_not_apply_old_observations(self):
        self.prepare(2, output=True)
        self.click("park", "external Version")
        old = self.task()["park"]["token"]
        self.click("unpark")
        self.click("park", "external Version")
        self.app.state("parked")
        self.assertNotIn("work-1-1", self.owner.requests)
        self.assertEqual(self.task(2)["state"], "accepted")
        new = self.task()["park"]["token"]
        self.assertNotEqual(old, new)
        for token, status in ((old, "stale"), (new, "applied")):
            msg = dict(request=base.token(), value=f"condition {token} {w.now() + 60} failed")
            self.assertEqual(w.notify(self.app.path, msg)["status"], status)
        self.assertEqual(self.app.step()["held"], [1])
        self.assertNotIn("work-1-1", self.owner.requests)
        self.click("retry", "Proceed after inspection")
        self.app.state("done")
        self.assertIn("work-1-2", self.owner.requests)

    def test_task_wait_and_no_cycles(self):
        self.prepare(2)
        for text in ("task 1", "task 2", "task 0", "after 604801", "after 0", "external", "external " + "x"*61):
            self.click("park", text, status="refused")
        self.click("home")
        self.click("open", "2")
        self.click("park", "task 1")
        self.app.state("done")
        self.assertLess(list(self.owner.requests).index("review-1-1"),
                        list(self.owner.requests).index("work-2-1"))

    def test_pre_dispatch_failure_never_takes_a_running_siblings_output(self):
        self.prepare(2, output=True)
        self.click("park", "external Version")
        key = self.task()["park"]["token"]
        self.app.until(lambda r: "work-2-1" in r["pending"])
        msg = dict(request=base.token(), value=f"condition {key} {w.now() + 60} failed")
        self.assertEqual(w.notify(self.app.path, msg)["status"], "applied")
        self.click("retry", "Retry after review")
        self.app.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-2-1"), keys.index("work-1-2"))

    def test_no_dependency_on_a_possible_output_owner(self):
        self.prepare(2, output=True)
        self.click("home")
        self.click("open", "2")
        self.click("defer", "task 1", status="refused")
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1,)])

    def test_returned_urgent_task_with_a_missing_slot_still_fits(self):
        self.prepare()
        self.click("park", "external Version")
        with w.store(self.app.path) as db:
            p = w.Project(db)
            p.tasks[1].update(urgent=True, admitted=1, work_role="writer", moved_from=3,
                              moved_to=2, note="Fix earlier", ordinal=2)
            p.meta["unavailable"].append(4)
            p.save()
        self.assertIn("unpark", self.app.offers())
        self.assertIn("Routing", str(self.app.view()))

    def test_review_deferral_and_wrong_member_refused_as_release_evidence(self):
        self.prepare()
        self.click("home")
        self.app.until(lambda r: "work-1-1" in r["pending"])
        self.click("pause")
        self.app.state("paused")
        self.click("open", "1")
        self.click("defer", "external Version")
        self.click("home")
        self.click("resume")
        self.owner.votes["review-1-1"] = 6
        self.app.state("parked")
        self.click("open", "1")
        self.click("unpark")
        self.app.state("done")
        with w.store(self.app.path) as db:
            task = w.Project(db).tasks[1]
            db.row_factory = None
            self.assertEqual(integration._release_runs(db, (1, 1), task),
                             [("work", "passed", "1"), ("review", "passed", "1")])
            db.execute("UPDATE stage_run SET slot=1 WHERE id='review-1-1-resume'")
            with self.assertRaises(integration.ReviewError):
                integration._release_runs(db, (1, 1), task)

    def test_old_sends_and_repeat_requests_cannot_defer(self):
        self.prepare()
        self.owner.votes["work-1-1"] = 6
        self.app.state("blocked")
        self.click("retry", "Retry")
        self.click("defer", "external Approval")
        self.owner.votes.update({"work-1-2": 6, "work-1-2-resume": 6})
        self.app.state("parked")
        self.click("unpark")
        self.assertNotIn("defer", self.app.offers())
        self.app.state("blocked")
        self.assertNotIn("park", self.task())
        self.click("retry", "Inspect")
        self.assertNotIn("continuation", self.task())
        self.app.state("done")
