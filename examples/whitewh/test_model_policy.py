"""Model routing over fixed session slots, using only the guest and scripted operator."""

import hashlib
import unittest
from unittest.mock import patch

import test_roster
import test_whitewh as base


class ModelPolicy(unittest.TestCase):
    def setUp(self):
        fixture = test_roster.Roster()
        self.addCleanup(fixture.doCleanups)
        fixture.install(6)
        self.w, self.app, self.owner = fixture.module, fixture.team, fixture.owner
        self.click, self.task, self.routing = fixture.click, fixture.task, fixture.routing
        self.sql = fixture.sql

    def revision(self):
        return self.app.view()["revision"]

    def event(self, stage, slots, number=1):
        digest = hashlib.sha256(f"approved {number} {stage} {slots}".encode()).hexdigest()
        return dict(request=base.token(), value=f"models {number} {stage} {self.revision()} {slots} {digest}")

    def apply(self, stage, slots, number=1):
        event = self.event(stage, slots, number)
        revision = self.revision()
        self.assertEqual(self.w.notify(self.app.path, event), {"status": "applied"}, event)
        self.assertEqual(self.revision(), revision + 1)
        route = self.task(number)["model_routes"][stage]
        self.assertEqual(route["digest"], event["value"].split()[-1])
        return route["slots"]

    def members(self, *pools):
        self.click("designer")
        self.click("members")
        for pool in pools:
            self.click("pool", pool)
        self.click("home")

    def test_revision_exact_replay_and_original_program_only(self):
        self.click("add", "Index the guide")
        stale = self.event("work", "3")
        self.click("add", "Record page totals")
        self.assertEqual(self.w.notify(self.app.path, stale), {"status": "stale"})
        old = self.app.form("approve")
        event = self.event("work", "4")
        with patch.object(self.w, "PLAN", {"name": "Other source"}):
            with self.assertRaises(ValueError):
                self.w.notify(self.app.path, event)
        self.assertNotIn("model_routes", self.task(1))
        self.w.notify(self.app.path, event)  # Lose the direct reply after the commit.
        self.assertEqual(self.w.outcome(self.app.path, {"request": event["request"]}), {"status": "applied"})
        revision = self.revision()
        self.assertEqual(self.w.notify(self.app.path, event), {"status": "applied"})
        changed = self.event("work", "3")
        self.assertEqual(self.w.notify(self.app.path, dict(changed, request=event["request"])), {"status": "refused"})
        self.assertEqual(self.w.notify(self.app.path, dict(event, request=base.token())), {"status": "stale"})
        # A fresh revision still cannot replace the original policy for this stage.
        self.assertEqual(self.w.notify(self.app.path, changed), {"status": "refused"})
        self.assertEqual(self.w.command(self.app.path, old), {"status": "stale"})
        self.assertEqual(self.revision(), revision)
        self.assertEqual(self.task(1)["owner"], 4)
        self.assertNotIn("model_routes", self.task(2))
        self.assertFalse(self.owner.requests)
        self.click("approve")
        before = self.task(1)
        self.assertEqual(self.w.notify(self.app.path, self.event("work", "3")), {"status": "stale"})
        self.assertEqual(self.w.notify(self.app.path, event), {"status": "applied"})
        self.assertEqual(self.task(1), before)

    def test_malformed_notifications_preserve_the_entire_draft(self):
        self.click("add", "Prepare examples")
        revision, before = self.revision(), self.task(1)
        fields = self.event("work", "2,3")["value"].split()
        bad = [fields[:-1], fields + ["extra"]]
        for i, values in ((1, ("0", "01", "-1")), (2, ("Work", "verify", "build", "owner", "land")),
                          (3, ("0", "0" + str(revision), "-1")),
                          (4, ("", "1,0", "2,7", "02", "2,,3", "2,3,", "3,2", "2,2", "2,+3", "2, 3")),
                          (5, ("a" * 63, "a" * 65, "A" * 64, "z" * 64))):
            for value in values:
                bad.append(fields[:i] + [value] + fields[i + 1:])
        for row in bad:
            with self.subTest(row=row):
                event = dict(request=base.token(), value=" ".join(row))
                self.assertEqual(self.w.notify(self.app.path, event), {"status": "refused"})
        self.assertEqual((self.revision(), self.task(1)), (revision, before))
        self.assertFalse(self.owner.requests)

    def test_missing_stage_or_empty_independent_role_intersection_refuses(self):
        self.members("writers 2,4", "qa 2,6")
        self.click("add", "Proofread the guide")
        self.routing(1)
        self.click("work-role", "writers")
        self.click("stage", "review qa")
        before, revision = self.task(1), self.revision()
        for stage, slots in (("work", "1,6"), ("work", "3,5"), ("review", "1,3"),
                             ("review", "2"), ("lead", "1"), ("test", "5")):
            with self.subTest(stage=stage, slots=slots):
                result = self.w.notify(self.app.path, self.event(stage, slots))
                self.assertEqual(result, {"status": "refused"})
                self.assertEqual((self.task(1), self.revision()), (before, revision))
        self.click("home")
        self.click("phases")
        self.click("mode")
        self.assertEqual(self.w.notify(self.app.path, self.event("work", "4")), {"status": "refused"})
        self.assertEqual(self.task(1), before)
        self.assertFalse(self.owner.requests)

    def test_role_intersections_follow_every_stage_through_return_and_lost_reply(self):
        self.members("writers 2,4,5", "qa 2,3,6")
        self.click("add", "Make search case insensitive")
        self.app.use(1, "code")
        self.routing(1)
        self.click("work-role", "writers")
        self.click("stage", "review qa")
        self.click("home")
        self.assertEqual(self.apply("work", "1,3,4,6"), [4])
        self.assertEqual(self.apply("review", "1,2,5"), [2])
        self.assertEqual(self.apply("test", "3"), [3])
        self.assertEqual(self.apply("lead", "5"), [5])
        routes = self.task(1)["model_routes"]
        self.assertFalse(self.owner.requests)
        self.click("approve")
        self.owner.votes["review-1-1"] = 3
        self.owner.after = "work-1-2"
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        # Earlier schedulers cannot enforce this restriction.
        self.assertEqual(self.sql("PRAGMA user_version"), [(901,)])
        for old, new in ((1, 2), (2, 1)):
            self.w.migrate(self.app.path, {"from": old, "to": new})
            self.assertEqual(self.sql("PRAGMA user_version"), [(900 + new,)])
            self.assertEqual(self.task(1)["model_routes"], routes)
        self.owner.after = None
        self.assertEqual(self.app.state("done")["completed"], 1)
        self.assertEqual(self.sql("SELECT ordinal,kind,slot FROM stage_run WHERE kind!='start' ORDER BY rowid"),
                         [(1, "work", 4), (1, "review", 2), (2, "work", 4), (2, "review", 2),
                          (2, "test", 3), (2, "lead", 5)])
        self.assertEqual(self.task(1)["model_routes"], routes)
        self.assertIn("review incomplete work", self.owner.requests["work-1-2"]["text"])
        for request, slot in self.sql("SELECT id,slot FROM stage_run WHERE kind!='start'"):
            self.assertEqual(self.owner.requests[request]["session"], self.owner.handles[slot - 1])
        self.assertNotIn("start-1", self.owner.requests)
        self.assertNotIn("start-6", self.owner.requests)

    def test_keep_incumbent_else_choose_lightest_eligible_queue(self):
        for title in ("Design icons", "Collect icons", "Update labels"):
            self.click("add", title)
        self.click("open", "2")
        self.click("assign", "2")
        self.click("home")
        self.assertEqual(self.apply("work", "2,3,4", 2), [2, 3, 4])
        self.assertEqual(self.task(2)["owner"], 2)  # Keep a busy but eligible incumbent.
        self.assertEqual(self.apply("work", "1,2,3,6", 3), [2, 3])
        self.assertEqual(self.task(3)["owner"], 3)
        self.assertEqual(self.apply("review", "2,4", 3), [2, 4])
        self.assertEqual(self.apply("review", "1,6", 2), [1, 6])
        self.click("approve")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT task,kind,slot FROM stage_run WHERE kind!='start' ORDER BY task,rowid"),
                         [(1, "work", 2), (1, "review", 6), (2, "work", 2), (2, "review", 6),
                          (3, "work", 3), (3, "review", 4)])

    def test_assignments_routes_and_roles_cannot_expand_a_reviewed_set(self):
        self.members("writers 2,3", "outside 5")
        self.click("add", "Add keyboard navigation")
        self.app.use(1, "code")
        self.routing(1)
        self.click("work-role", "writers")
        self.click("home")
        self.assertEqual(self.apply("work", "2,3,5"), [2, 3])
        for stage, slot in (("review", "4"), ("test", "5"), ("lead", "1")):
            self.apply(stage, slot)
        approved = self.task(1)["model_routes"]
        self.click("open", "1")
        self.click("assign", "5", status="refused")
        self.click("assign", "3")  # Clearing the named role cannot widen the mask.
        self.click("assign", "5", status="refused")
        self.click("settings")
        for routes in ("6 5 1", "4 2 1", "4 5 6", "0 0 0"):
            self.click("routes", routes, status="refused")
        self.click("routing")
        self.click("work-role", "outside", status="refused")
        for route in ("review 6", "review outside", "test 4", "lead 6", "review -"):
            self.click("stage", route, status="refused")
        self.assertEqual(self.task(1)["model_routes"], approved)
        self.click("home")
        self.click("approve")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT kind,slot FROM stage_run WHERE kind!='start' ORDER BY rowid"),
                         [("work", 3), ("review", 4), ("test", 5), ("lead", 1)])

    def test_standby_and_policy_have_to_agree_in_both_edit_orders(self):
        self.click("add", "Prepare release notes")
        self.routing(1)
        self.click("standby", "3")
        before = self.task(1)
        self.assertEqual(self.w.notify(self.app.path, self.event("work", "2,4")), {"status": "refused"})
        self.assertEqual(self.task(1), before)
        self.assertEqual(self.apply("work", "2,3"), [2, 3])
        self.click("standby", "4", status="refused")
        self.click("home")
        self.click("approve")
        self.owner.reject["start-2"] = "stale"
        self.owner.after = "start-2"
        with self.assertRaises(base.LostReply):
            self.app.step()
        self.owner.unknown = "start-2"
        self.assertEqual(self.app.step()["pending"], ["start-2"])
        self.assertEqual(list(self.owner.requests), ["start-2"])
        self.owner.unknown = None
        self.app.state("done")
        self.assertEqual(list(self.owner.requests), ["start-2", "start-3", "work-1-1", "start-6", "review-1-1"])
        self.assertEqual(self.owner.requests["work-1-1"]["session"], self.owner.handles[2])
        self.assertEqual(self.task(1)["model_routes"]["work"]["slots"], [2, 3])

    def test_reassignment_after_abandonment_stays_eligible_and_independent(self):
        self.click("add", "Update keyboard shortcuts")
        self.apply("work", "2,4")
        self.apply("review", "3,6")
        self.click("approve")
        self.owner.hold.add("work-1-1")
        self.app.until(lambda _: self.sql("SELECT state FROM stage_run WHERE id='work-1-1'") == [("delivered",)])
        self.owner.replies["work-1-1"] = dict(status="refused", reason="abandoned")
        self.app.state("blocked")
        self.click("open", "1")
        self.click("reassign", "3 retry", status="refused")
        self.click("reassign", "4 retry")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT ordinal,slot,state FROM attempt ORDER BY ordinal"),
                         [(1, 2, "held"), (2, 4, "accepted")])
        self.assertEqual(self.owner.requests["review-1-2"]["session"], self.owner.handles[5])
        self.assertNotIn("start-3", self.owner.requests)

    def test_automatic_balancing_skips_an_idle_worker_outside_the_policy(self):
        self.click("designer")
        self.click("catalog")
        self.click("default", "none")
        self.click("home")
        for title in ("Slow import", "Quick query", "Collect counts", "Open report", "[2,3,4] Check totals"):
            self.click("add", title)
        self.assertEqual(self.task(5)["owner"], 2)
        self.apply("work", "2,4", 5)
        self.click("phases")
        self.click("balance")
        self.click("home")
        self.owner.hold.add("work-1-1")
        self.click("approve")
        self.app.until(lambda r: r["completed"] == 4)
        self.assertEqual(self.owner.requests["work-5-1"]["session"], self.owner.handles[3])
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.app.state("done")["completed"], 5)

    def test_candidate_work_cannot_displace_the_only_eligible_reviewer(self):
        self.click("add", "Verify a saved search")
        self.apply("review", "4")
        before = self.task(1)
        self.assertEqual(self.w.notify(self.app.path, self.event("work", "4")), {"status": "refused"})
        self.assertEqual(self.task(1), before)
        self.apply("work", "4,5")
        self.assertEqual(self.task(1)["owner"], 5)
        self.click("approve")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT kind,slot FROM stage_run WHERE kind!='start' ORDER BY rowid"),
                         [("work", 5), ("review", 4)])

    def test_later_phase_reuses_the_same_session_without_redirecting_a_running_job(self):
        self.click("add", "Collect field names")
        self.apply("work", "2")
        self.owner.hold.add("work-1-1")
        self.click("approve")
        self.app.until(lambda _: self.sql("SELECT state FROM stage_run WHERE id='work-1-1'") == [("delivered",)])
        first = self.owner.requests["work-1-1"].copy()
        self.assertEqual(self.w.notify(self.app.path, self.event("work", "3")), {"status": "stale"})
        self.click("phases")
        self.click("extend", "Validation")
        self.click("add", "Validate field names")
        self.apply("work", "2", 2)
        self.click("approve")
        self.app.step()
        self.assertEqual(list(self.owner.requests), ["start-2", "work-1-1"])
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.app.state("done")["completed"], 2)
        self.assertEqual(self.owner.requests["work-1-1"], first)
        self.assertEqual(self.owner.requests["work-2-1"]["session"], first["session"])
        self.assertNotIn("start-3", self.owner.requests)

    def test_checker_selection_skips_the_standby_author_when_an_independent_match_exists(self):
        self.click("add", "Add usage examples")
        self.routing(1)
        self.click("standby", "3")
        self.apply("review", "3,4")
        self.click("home")
        self.click("approve")
        self.owner.reject["start-2"] = "stale"
        self.app.state("done")
        self.assertEqual(self.sql("SELECT kind,slot FROM stage_run WHERE kind!='start' ORDER BY rowid"),
                         [("work", 3), ("review", 4)])

    def test_policy_invalidates_a_whole_plan_preview_and_cannot_be_dropped_by_an_edit(self):
        self.click("add", "Create the glossary")
        self.click("phases")
        self.click("extend", "Validation")
        self.click("add", "Check definitions")

        def preview():
            self.click("review-plan")
            values = []
            for _ in range(3):
                page = self.app.view()
                values.extend(r["value"] for r in page["rows"] if "eligible model slots" in r["label"])
                if "next" not in self.app.offers():
                    return values
                self.click("next")
            self.fail("Unexpected review length")

        self.assertEqual(preview(), [])
        stale = self.app.form("approve-plan")
        self.apply("review", "1,4", 2)
        self.assertEqual(self.w.command(self.app.path, stale), {"status": "stale"})
        self.assertNotIn("approve-plan", self.app.offers())
        self.click("open", "2")
        self.click("pipeline", "none", status="refused")
        self.click("home")
        self.click("phases")
        self.assertNotIn("mode", self.app.offers())
        self.click("home")
        self.click("designer")
        self.click("templates")
        self.assertNotIn("save", self.app.offers())
        self.click("home")
        self.assertEqual(preview(), ["Review 1,4"])
        self.assertFalse(self.owner.requests)
        self.click("approve-plan")
        self.app.state("done")
        self.assertEqual(self.owner.requests["review-2-1"]["session"], self.owner.handles[0])

    def test_subteam_cannot_override_the_only_approved_lead(self):
        self.click("add", "Check API examples")
        self.app.use(1, "check")
        self.click("add", "[1] Publish examples")
        self.apply("lead", "1")
        self.routing(2)
        self.click("subteam")
        self.click("delegate", "1", status="refused")
        self.assertNotIn("parent", self.task(1))
        self.click("home")
        self.click("approve")
        self.app.state("done")
        self.assertEqual(self.owner.requests["lead-1-1"]["session"], self.owner.handles[0])


if __name__ == "__main__":
    unittest.main()
