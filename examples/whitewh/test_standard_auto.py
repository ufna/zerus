"""Standard draft admission through the public pages and a private scripted operator."""

import json
import os
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from scripts.extensions.provider_lab import session_host
import test_findings
from test_plan_approval import plan, task
import test_whitewh as base
import whitewh as w


class StandardAuto(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()
        self.click, self.owner = self.app.click, self.app.owner

    def meta(self):
        return json.loads(self.app.sql("SELECT data FROM team")[0][0])

    def released(self):
        return [phase["released"] for phase in self.meta()["phases"]]

    def controls(self, location=base.SOURCE_PAGE):
        self.click("phases", location=location)
        self.click("standard", location=location)

    def enable(self, location=base.SOURCE_PAGE):
        self.controls(location)
        return self.click("standard-on", "standard", location)

    def notices(self):
        return w.groups(self.app.path, {"features": ["notices/1"]})["notices"]

    def test_existing_plan_parallel_work_dependencies_and_barrier_survive_lost_delivery(self):
        data = plan([task(1)], [task(2), dict(task(3, deps=[1]), owner=3)], [task(4)], barrier=False)
        data["phases"][-1]["barrier"] = True
        with patch.object(w, "PLAN", data):
            self.assertEqual(self.app.step()["status"], "draft")
            self.assertTrue(self.notices())
            activation = self.enable()
            self.assertFalse(self.notices())
            self.assertFalse(self.owner.requests)
            self.assertEqual(self.released(), [False, False, False])
            self.owner.hold.add("work-1-1")
            self.owner.after = "work-2-1"
            with self.assertRaises(base.LostReply):
                self.app.state("done")
            self.assertEqual(self.released(), [True, True, False])
            self.app.until(lambda r: r["completed"] == 1)
            self.assertNotIn("work-3-1", self.owner.requests)
            self.assertNotIn("work-4-1", self.owner.requests)
            self.owner.replies["work-1-1"]["result"] = 1
            self.assertEqual(self.app.state("done")["completed"], 4)
            steps = list(self.owner.requests)
            self.assertLess(steps.index("review-1-1"), steps.index("work-3-1"))
            self.assertLess(steps.index("review-3-1"), steps.index("work-4-1"))
            phases = self.meta()["phases"]
            self.assertEqual({phase["auto_accepted"] for phase in phases}, {activation["revision"] + 1})
            self.assertGreater(phases[-1]["revision"], phases[0]["revision"])

    def test_empty_opt_in_covers_future_complete_phases_but_never_draft_editors(self):
        grant = self.enable(base.PAGE)
        self.click("home")
        self.click("add", "Work in progress")
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertFalse(self.owner.calls)
        self.controls()
        self.click("standard-final", "[2] Invalid", status="refused")
        self.click("standard-final", "[1] Finish examples")
        self.assertFalse(self.owner.calls)
        self.assertEqual(self.app.state("done")["completed"], 2)
        self.click("phases")
        self.click("extend", "More work")
        self.controls()
        self.click("standard-final", "[2] Add index")
        self.assertEqual(self.app.state("done")["completed"], 3)
        self.assertEqual([x["auto_accepted"] for x in self.meta()["phases"]], [grant["revision"] + 1] * 2)
        self.click("phases")
        self.click("extend", "Session steps")
        self.click("designer")
        self.click("session")
        self.click("step", "Manual only")
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertNotIn("work-4-1", self.owner.requests)
        self.click("templates")
        self.click("save", "Solo")
        self.click("apply", "Solo")
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertEqual(self.released(), [True, True, False, False])

    def test_stale_surface_invalid_confirmation_and_pause_never_activate_or_replay(self):
        self.click("add", "Pending")
        self.controls()
        self.click("standard-on", "1", status="refused")
        tab = dict(surface="tab", selection=base.token(), member=base.token())
        self.click("standard-on", "standard", tab, status="refused")
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1,)])
        before = self.app.form("standard-on", "standard")
        self.click("home")
        self.click("add", "New draft")
        self.assertEqual(w.command(self.app.path, before), {"status": "stale"})
        event = self.enable()
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertEqual(w.command(self.app.path, dict(event, id="standard-off")), {"status": "refused"})
        self.click("pause")
        self.assertNotIn("standard-on", self.app.offers())
        self.click("resume")
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertNotIn("standard_auto", self.meta())
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertFalse(self.owner.calls)

    def test_hold_survives_switch_changes_and_parallel_phase_waits_for_manual_approval(self):
        self.click("add", "Check design")
        self.click("phases")
        self.click("extend", "Can run in parallel")
        self.click("add", "Write tests")
        self.click("phases")
        self.click("barrier")
        self.click("select", "1")
        self.enable()
        self.click("standard-hold")
        self.click("standard-off")
        self.assertIn("Held for manual review", str(self.app.view()))
        self.click("standard-on", "standard")
        self.assertEqual(list(self.meta()["standard_auto"]["drafts"]), ["2"])
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertFalse(self.owner.calls)
        self.click("home")
        self.click("approve")
        self.app.step()
        self.assertEqual(self.released(), [True, True])
        self.assertNotIn("auto_accepted", self.meta()["phases"][0])

    def test_only_unchanged_drafts_can_release_and_open_links_lock_on_release(self):
        self.click("add", "Prepare")
        self.click("add", "[1] Publish")
        self.enable()
        self.click("home")
        self.click("open", "1")
        self.click("edit", "Temporary")
        self.click("edit", "Prepare")
        self.assertFalse(self.meta()["standard_auto"]["drafts"])
        self.assertEqual(self.app.step()["status"], "draft")
        self.click("home")
        self.controls()
        self.click("standard-off")
        self.click("standard-on", "standard")
        self.click("home")
        self.click("open", "2")
        self.click("links")
        self.click("drop-1")
        stale = self.app.form("save")
        self.app.step()
        self.assertEqual(w.command(self.app.path, stale), {"status": "stale"})
        self.click("save", status="refused")
        self.assertEqual(self.app.state("done")["completed"], 2)
        self.assertLess(list(self.owner.requests).index("review-1-1"), list(self.owner.requests).index("work-2-1"))

    def test_barrier_remains_a_draft_while_work_runs_and_edit_withdraws_it(self):
        self.click("add", "Run first")
        self.click("approve")
        self.owner.hold.add("work-1-1")
        self.app.until(lambda r: "work-1-1" in r["pending"])
        self.click("phases")
        self.click("extend", "Behind a barrier")
        self.click("add", "Run last")
        self.enable()
        self.assertIn("Wait for phase 1", str(self.app.view()))
        self.app.step()
        self.click("phases")
        self.click("balance")
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.app.state("draft")["completed"], 1)
        self.assertEqual(self.released(), [True, False])
        self.assertIn("Phases (2)", str(self.notices()))

    def test_policy_reversion_free_mode_and_migration_retire_the_grant(self):
        self.click("add", "Wait for policy")
        self.enable()
        self.click("home")
        self.click("designer")
        self.click("members")
        self.click("role", "2 Writer")
        self.click("role", "2 Worker A")
        self.assertNotIn("standard_auto", self.meta())
        self.click("home")
        self.enable()
        self.click("phases")
        self.click("mode")
        self.assertNotIn("standard", self.app.offers())
        self.assertNotIn("standard_auto", self.meta())
        self.click("mode")
        self.click("standard")
        for old, new in ((1, 2), (2, 1)):
            self.click("standard-on", "standard")
            event = self.app.form("standard-off")
            w.migrate(self.app.path, {"from": old, "to": new})
            self.assertEqual(self.app.sql("PRAGMA user_version"), [(2200 + new,)])
            self.assertEqual(w.command(self.app.path, event), {"status": "stale"})
            self.assertNotIn("standard_auto", self.meta())
            self.assertEqual(self.app.step()["status"], "draft")
            self.assertFalse(self.owner.calls)

    def test_desktop_and_invalid_routes_never_acquire_operator_approval(self):
        self.click("add", "Build package")
        self.app.use(1, "release")
        self.controls(base.PAGE)
        self.assertIn("console.py installed attach", str(self.app.view(base.PAGE)))
        self.click("standard-on", "standard", base.PAGE, status="refused")
        self.click("home")
        self.click("open", "1")
        self.click("assign", "4")
        self.click("home")
        self.controls()
        self.assertIn("different executor", str(self.app.view()))
        self.click("standard-on", "standard", status="refused")
        self.assertFalse(self.owner.requests)
        self.click("home")
        self.click("open", "1")
        self.click("assign", "2")
        self.click("home")
        self.enable()
        gate = self.app.state("build")
        self.assertEqual(self.app.step()["ticket"], gate["ticket"])
        self.assertNotIn("lead-1-1", self.owner.requests)

    def test_cumulative_budget_checked_again_for_each_parallel_draft(self):
        self.click("add", "First")
        self.click("phases")
        self.click("extend", "Second")
        self.click("add", "Second")
        self.click("phases")
        self.click("barrier")
        self.click("home")
        self.enable()
        with patch.object(w, "EFFECTS", 6):  # Four operations each, seven together.
            self.assertEqual(self.app.state("draft")["effects"], 4)
        self.assertEqual(self.released(), [True, False])
        self.assertIn("Phases (2)", str(self.notices()))
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertNotIn("start-3", self.owner.requests)

    def test_balancing_uses_a_bound_worker_in_the_approved_role(self):
        self.click("designer")
        self.click("members")
        self.click("pool", "writers 2,3")
        self.click("default-role", "writers")
        self.click("home")
        self.click("add", "Long job")
        self.click("add", "Warm the second worker")
        self.click("add", "[2] Next job")
        self.owner.hold.add("work-1-1")
        self.click("phases")
        self.click("balance")
        self.click("standard")
        self.click("standard-on", "standard")
        self.app.until(lambda r: r["completed"] == 2)
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.handles[2])
        self.assertEqual(self.owner.requests["review-3-1"]["session"], self.owner.handles[3])

    def test_all_eight_phases_and_indexed_findings_checkpoint(self):
        module = test_findings.variant()
        port = SimpleNamespace(valid_request=session_host._session_request)
        with patch.object(base, "w", module), patch.object(base, "protocol", port):
            for i in range(1, 9):
                if i > 1:
                    self.click("phases")
                    self.click("extend", f"Phase {i}")
                self.click("add", f"Assignment {i}")
            module.migrate(self.app.path, {"from": 1, "to": 2})
            self.enable()
            self.assertEqual(self.app.sql("PRAGMA user_version"), [(2302,)])
            self.assertEqual(len(self.meta()["standard_auto"]["drafts"]), 8)
            self.assertEqual(self.app.state("done")["completed"], 8)

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Opt in to Bubblewrap")
    def test_isolated_worker_advances_through_a_barrier_on_one_opt_in(self):
        import test_control
        operator = test_control.Control()
        self.addCleanup(operator.doCleanups)
        operator.setUp()
        operator.install()
        operator.click("add", "Prepare glossary")
        operator.click("phases")
        operator.click("extend", "Finish")
        operator.click("add", "[1] Review glossary")
        operator.click("phases")
        operator.click("standard")
        operator.click("standard-on", "standard")
        with patch.object(test_control.control, "wait_cycle"):
            report = operator.cli("watch", "--seconds", "30", "--until-done")
        self.assertEqual((report["stop"], report["completed"], report["effects"]), ("done", 2, 7))
        self.assertEqual(operator.messages, [f"codex/fixture/member{n}" for n in (2, 4, 3, 4)])


if __name__ == "__main__":
    unittest.main()
