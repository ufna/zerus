"""A single review can release a fixed set of phases without bypassing the scheduler."""

import unittest
from unittest.mock import patch

import test_whitewh as base
import whitewh as w


def task(number, pipeline="docs", deps=()):
    return dict(text=f"Write section {number}", criteria=f"Example {number}", owner=2 + (number - 1) % 2,
                minutes=30, pipeline=pipeline, deps=list(deps))


def plan(*groups, barrier=True):
    phases = [dict(name=f"Delivery {i}", barrier=i == 1 or barrier, tasks=group)
              for i, group in enumerate(groups, 1)]
    return dict(format="whitewh.team/1", name="Field guide", goal="Document the release",
                members=["Lead", "Writer", "Editor", "Reviewer"], phases=phases)


class PlanApproval(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()
        self.click, self.owner = self.app.click, self.app.owner

    def draft(self, *groups, barrier=True):
        data = plan(*(groups or ([task(1)], [task(2)])), barrier=barrier)
        seed = patch.object(w, "PLAN", data)
        seed.start()
        self.addCleanup(seed.stop)
        self.untouched()
        return data

    def untouched(self):
        report = self.app.step()
        self.assertEqual((report["status"], report["effects"], report["pending"]), ("draft", 0, []))
        self.assertFalse(self.owner.requests)
        self.assertFalse(self.owner.calls)

    def phases(self):
        with w.store(self.app.path) as db:
            return w.team(db)["phases"]

    def review(self, *, allowed=True, location=base.SOURCE_PAGE):
        self.click("review-plan", location=location)
        rows = []
        for _ in range(128):
            page = self.app.view(location)
            self.assertLessEqual(len(page["rows"]), 12)
            rows.extend(page["rows"])
            actions = {a["id"]: a for a in page["actions"]}
            if "next" not in actions:
                self.assertEqual("approve-plan" in actions, allowed, page)
                if allowed:
                    self.assertNotIn("input", actions["approve-plan"])
                self.untouched()
                return rows
            self.assertNotIn("approve-plan", actions)
            self.click("next", location=location)
        self.fail("Review failed to reach the final page")

    def test_desktop_can_fix_measured_drafts_before_approving_the_plan(self):
        self.draft([task(1)], [task(2, "release")])
        desktop = dict(base.PAGE, features=["input.choices/1"])
        self.assertIn("approve", self.app.offers(desktop))  # This phase has no operator gates.
        rows = self.review(allowed=False, location=desktop)
        self.assertIn("Phase 2, task #2", str(rows))
        self.assertIn("console.py installed attach", str(rows))
        self.assertIn("approve-plan", self.app.offers(base.SOURCE_PAGE))
        self.click("approve-plan", location=desktop, status="refused")
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.click("home", location=desktop)
        self.click("phases", location=desktop)
        self.click("select", "2", desktop)
        self.click("approve", location=desktop, status="refused")
        self.untouched()
        self.click("open", "2", desktop)
        self.click("pipeline", "desktop", desktop)
        self.click("home", location=desktop)
        self.review(location=desktop)
        self.click("approve-plan", location=desktop)
        self.assertEqual(self.app.state("waiting")["gate"], "owner")
        self.click("workflow", location=desktop)
        self.click("waiting", location=desktop)
        self.click("pass", "1" * 64, desktop)
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_custom_build_and_publication_check_the_actual_stages_on_submit(self):
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("builder")
        self.click("append-gate", "build")
        self.click("save", "check-build")
        self.click("home")
        self.click("add", "Review the package")
        for pipeline in ("publish", "check-build"):
            self.app.use(1, pipeline)
            self.assertIn("approve", self.app.offers(base.SOURCE_PAGE))
            for loc in (base.PAGE, dict(base.PAGE, sourceOperator=True), dict(base.PAGE, sourceOperator="1")):
                self.assertNotIn("approve", self.app.offers(loc))
                self.click("approve", location=loc, status="refused")
            self.untouched()
        self.app.use(1, "code")
        self.click("approve", location=base.PAGE)
        self.assertEqual(self.app.state("done")["completed"], 1)

    def test_unspecified_acceptance_is_visible_before_release(self):
        self.draft([dict(task(1), criteria="")], [dict(task(2), criteria="")])
        rows = self.review()
        self.assertEqual([r["label"] for r in rows if "Acceptance not specified" in r["value"]],
                         ["#1 acceptance", "#2 acceptance"])
        self.click("home")
        self.untouched()

    def test_subteam_cannot_offer_a_correction_reserved_for_the_primary_lead(self):
        self.draft([task(1, "release"), task(2, "check", [1])], [task(3)])
        self.click("open", "1")
        self.click("settings")
        self.click("rounds", "1 lead")
        self.click("home")
        self.click("open", "2")
        self.click("settings")
        self.click("routing")
        self.click("subteam")
        self.click("delegate", "1")
        self.click("home")
        rows = self.review()
        limit = next(row["value"] for row in rows if row["label"] == "#1 at the limit")
        self.assertIn("Hold for you", limit)
        self.assertNotIn("may request", limit)

    def test_one_decision_preserves_barrier_and_survives_lost_command_and_send_replies(self):
        self.draft()
        self.owner.hold.add("review-1-1")
        rows = self.review()
        for name in ("Write section 1", "Write section 2", "Delivery 1", "Delivery 2"):
            self.assertIn(name, [row["value"] for row in rows])
        event = self.app.form("approve-plan")
        w.command(self.app.path, event)  # Lose the direct reply after committing the decision.
        self.assertEqual(w.outcome(self.app.path, {"request": event["request"]}), {"status": "applied"})
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertEqual(w.command(self.app.path, dict(event, id="approve")), {"status": "refused"})
        self.assertEqual(w.command(self.app.path, dict(event, request=base.token())), {"status": "stale"})
        self.assertFalse(self.owner.requests)
        self.assertEqual([(p["released"], p["revision"]) for p in self.phases()],
                         [(True, event["revision"] + 1)] * 2)

        self.app.until(lambda r: "review-1-1" in r["pending"])
        for _ in range(2):
            self.assertEqual(self.app.step()["completed"], 0)
        self.assertNotIn("start-3", self.owner.requests)
        self.owner.replies["review-1-1"]["result"] = 1
        self.owner.after = "work-2-1"
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        report = self.app.state("done")
        self.assertEqual((report["completed"], report["effects"]), (2, 7))
        self.assertEqual(list(self.owner.requests), ["start-2", "work-1-1", "start-4", "review-1-1",
                                                     "start-3", "work-2-1", "review-2-1"])
        self.assertNotIn("review-plan", self.app.offers())

        # A later draft stays unapproved, including after a duplicate of the original decision.
        self.click("phases")
        self.click("extend", "Appendix")
        self.click("add", "Add examples")
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertNotIn("review-plan", self.app.offers())
        self.click("approve-plan", status="refused")
        self.assertEqual(self.app.step()["status"], "draft")
        self.assertEqual([p["released"] for p in self.phases()], [True, True, False])
        self.assertNotIn("work-3-1", self.owner.requests)

    def test_parallel_phase_runs_only_its_independent_work(self):
        # #3 has a free worker once #2 exits, but still depends on #1's acceptance.
        self.draft([task(1)], [task(2), dict(task(3, deps=[1]), owner=3)], barrier=False)
        self.owner.hold.add("work-1-1")
        self.review()
        self.click("approve-plan")
        self.app.until(lambda r: r["completed"] == 1)
        self.assertIn("review-2-1", self.owner.requests)
        self.assertEqual(self.app.step()["completed"], 1)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.app.state("done")["completed"], 3)
        steps = list(self.owner.requests)
        self.assertLess(steps.index("review-1-1"), steps.index("work-3-1"))

    def test_release_still_waits_for_exact_build_evidence(self):
        self.draft([task(1, "release")], [task(2)])
        self.review()
        self.click("approve-plan")
        gate = self.app.state("build")
        self.assertEqual(gate["build_task"], 1)
        self.assertEqual(self.app.step()["ticket"], gate["ticket"])
        self.assertNotIn("lead-1-1", self.owner.requests)
        self.assertNotIn("work-2-1", self.owner.requests)
        reply = dict(request=base.token(), value=gate["ticket"] + " pass " + "a" * 64)
        self.assertEqual(w.notify(self.app.path, reply), {"status": "applied"})
        self.assertEqual(self.app.state("done")["completed"], 2)
        steps = list(self.owner.requests)
        self.assertLess(steps.index("lead-1-1"), steps.index("work-2-1"))

    def test_standard_phase_approval_remains_independent(self):
        self.draft()
        self.assertIn("review-plan", self.app.offers())
        self.click("approve")
        self.assertEqual(self.app.state("draft")["completed"], 1)
        self.assertNotIn("start-3", self.owner.requests)
        self.click("phases")
        self.click("select", "2")
        self.assertNotIn("review-plan", self.app.offers())
        self.click("approve")
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_wrong_surface_extra_value_and_stale_review_cannot_approve(self):
        self.draft()
        self.click("approve-plan", status="refused")
        self.review()
        self.click("approve-plan", "yes", status="refused")
        self.click("approve-plan", location=dict(surface="tab", selection=base.token(), member=base.token()),
                   status="refused")
        stale = self.app.form("approve-plan")
        self.click("home")
        self.click("add", "Unreviewed change")
        self.assertEqual(w.command(self.app.path, stale), {"status": "stale"})
        self.assertEqual(w.outcome(self.app.path, stale), {"status": "stale"})
        self.click("approve-plan", status="refused")
        self.untouched()

    def test_later_phase_cannot_use_its_author_as_reviewer(self):
        self.draft()
        self.click("open", "2")
        self.click("assign", "4")
        self.click("home")
        self.click("phases")
        self.click("select", "1")
        self.assertIn("approve", self.app.offers())
        self.review(allowed=False)
        self.click("approve-plan", status="refused")
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()

    def test_independent_draft_edit_invalidates_the_visible_confirmation(self):
        self.draft()
        self.review()
        event = self.app.form("approve-plan")
        # Simulate another writer editing the draft without navigating away.
        with w.store(self.app.path) as db:
            p = w.Project(db)
            p.add("Unreviewed change")
            p.save(force=True)
        self.assertEqual(w.command(self.app.path, event), {"status": "stale"})
        self.assertNotIn("approve-plan", self.app.offers())
        self.click("approve-plan", status="refused")
        self.untouched()

    def test_single_phase_empty_phase_and_free_mode_keep_separate_controls(self):
        self.click("add", "First step")
        self.assertNotIn("review-plan", self.app.offers())
        self.click("phases")
        self.click("extend", "Later")
        self.assertNotIn("review-plan", self.app.offers())
        self.click("add", "Second step")
        self.assertIn("review-plan", self.app.offers())
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.assertNotIn("review-plan", self.app.offers())
        self.click("approve-plan", status="refused")
        self.untouched()

    def test_budget_counts_the_standby_send_in_a_different_phase(self):
        self.draft()
        self.click("open", "2")
        self.click("settings")
        self.click("routing")
        self.click("standby", "2")
        self.click("home")
        self.click("phases")
        self.click("select", "1")
        # Both candidate workers already need a start. Only the extra send costs more.
        with patch.object(w, "EFFECTS", 7):
            self.review(allowed=False)
            self.click("approve-plan", status="refused")
        self.untouched()

    def test_long_brief_and_all_eight_phases_remain_readable_before_approval(self):
        groups = [[dict(task(n), details="x" * 475 + f"end-{n}")] for n in range(1, 9)]
        self.draft(*groups)
        rows = self.review()
        for n, (item,) in enumerate(groups, 1):
            self.assertIn(item["text"], [row["value"] for row in rows])
            self.assertIn(item["criteria"], [row["value"] for row in rows])
            parts = [row["value"] for row in rows if row["label"].startswith(f"#{n} details")]
            self.assertEqual("".join(parts), item["details"])
        self.click("home")
        self.untouched()

    def test_one_pass_budget_is_for_the_union_of_all_starts_and_sends(self):
        tasks = [task(i, "none" if i <= 2 else "docs") for i in range(1, 65)]
        data = self.draft(tasks[:32], tasks[32:])
        self.assertEqual(w.validate_plan(data)["operations"], 129)
        self.assertIn("approve", self.app.offers())  # Just the first phase fits.
        self.click("next")
        self.assertNotIn("review-plan", self.app.offers())
        self.click("prev")
        rows = self.review(allowed=False)
        self.assertIn("129 of 128 operations", rows[0]["value"])
        self.click("approve-plan", status="refused")
        self.click("home")
        self.app.use(3, "none")
        rows = self.review()
        self.assertIn("128 of 128 operations", rows[0]["value"])
        self.click("prev")
        self.assertNotIn("approve-plan", self.app.offers())
        self.click("approve-plan", status="refused")
        self.click("next")
        self.click("approve-plan")
        report = self.app.state("done")
        self.assertEqual((report["completed"], report["effects"]), (64, 128))


if __name__ == "__main__":
    unittest.main()
