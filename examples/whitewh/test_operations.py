"""Long-running team controls against a private, deterministic session port."""

import json
import unittest
from unittest.mock import patch

import test_whitewh as base
import whitewh as w


class Operations(unittest.TestCase):
    def setUp(self):
        self.team = base.WhiteWh()
        self.team.setUp()
        self.addCleanup(self.team.doCleanups)
        self.click, self.sql = self.team.click, self.team.sql
        self.view, self.offers = self.team.view, self.team.offers
        self.owner = self.team.owner

    def task(self, number):
        return json.loads(self.sql(f"SELECT data FROM task WHERE number={number}")[0][0])

    def operations(self):
        self.click("workflow")
        self.click("operations")

    def inbox(self):
        self.operations()
        self.click("inbox")

    def free(self):
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")

    def running_standard(self, auto=False):
        self.owner.hold.add("work-1-1")
        self.click("add", "Prepare examples")
        if auto:
            self.click("phases")
            self.click("standard")
            self.click("standard-on", "standard")
            self.click("home")
        else:
            self.click("approve")
        self.team.until(lambda r: "work-1-1" in r["pending"])

    def blocked_code(self):
        self.owner.votes["work-1-1"] = 2
        self.click("add", "Fix selection")
        self.team.use(1, "code")
        self.click("approve")
        self.team.state("blocked")
        self.click("open", "1")

    def test_all_prior_authors_are_excluded_from_test_review_and_lead(self):
        self.blocked_code()
        c = self.click
        # A move from A to B would otherwise select A as the default tester.
        c("assign", "3", status="refused")
        c("settings")
        c("routes", "4 4 1")
        c("task")
        c("assign", "3")
        c("settings")
        for value in ("2 4 1", "4 2 1", "4 4 2"):
            c("routes", value, status="refused")
        c("home")
        c("designer")
        c("members")
        c("pool", "qa 2,3,4")
        c("open", "1")
        c("settings")
        c("routing")
        for kind in ("review", "test", "lead"):
            c("stage", kind + " 2", status="refused")
        c("stage", "review qa")
        self.assertEqual(self.task(1)["routes"][0], 4)
        c("settings")
        c("task")
        c("retry", "Use the other worker")
        self.team.state("done")
        self.assertEqual(self.sql("SELECT slot FROM attempt ORDER BY ordinal"), [(2,), (3,)])
        self.assertEqual(self.sql("SELECT slot FROM stage_run WHERE kind IN ('review','test','lead') ORDER BY rowid"),
                         [(4,), (4,), (1,)])

    def legacy_move(self):
        # Emulate an older provider that checked only the current owner.
        self.click("assign", "3")
        self.click("retry", "Try again")

    def test_old_unsafe_route_is_held_before_another_reservation(self):
        self.blocked_code()
        with patch.object(w.Project, "authors_to_exclude", lambda _, task: {task["owner"]}):
            self.legacy_move()
        before = dict(self.owner.requests)
        self.team.state("blocked")
        self.assertEqual(self.owner.requests, before)
        self.assertIn("earlier author", str(self.view()))
        self.assertNotIn("retry", self.offers())

    def test_already_submitted_legacy_self_review_is_reconciled_without_acceptance(self):
        self.blocked_code()
        self.owner.hold.add("test-1-2")
        with patch.object(w.Project, "authors_to_exclude", lambda _, task: {task["owner"]}):
            self.legacy_move()
            self.team.until(lambda r: "test-1-2" in r["pending"])
        self.assertNotIn("assign", self.offers())
        self.owner.replies["test-1-2"]["result"] = 1
        self.assertEqual(self.team.state("blocked")["held"], [1])
        self.assertNotIn("lead-1-2", self.owner.requests)
        self.assertEqual(self.sql("SELECT state,result FROM stage_run WHERE id='test-1-2'"), [("invalid", "1")])

    def test_priority_orders_unstarted_work_but_respects_dependencies_and_reservations(self):
        c = self.click
        c("designer")
        c("catalog")
        c("default", "none")
        c("home")
        c("add", "Prerequisite")
        c("add", "Ordinary")
        self.operations()
        c("urgent", "Priority correction")
        c("urgent", "[1] Dependent correction")
        c("priority", "2 urgent")
        c("priority", "2 normal")
        c("priority", "1 high", status="refused")
        self.assertTrue(self.team.step()["idle"])
        c("home")
        for n in (2, 4):
            c("open", str(n))
            c("assign", "2")
            c("home")
        self.owner.hold.add("work-3-1")
        c("approve")
        self.team.until(lambda r: "work-3-1" in r["pending"])
        self.operations()
        c("priority", "3 normal", status="refused")
        self.owner.replies["work-3-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual([k for k in self.owner.requests if k.startswith("work-")],
                         ["work-3-1", "work-1-1", "work-4-1", "work-2-1"])
        c("workflow")
        c("board")
        c("hide")
        self.assertNotIn("graph", self.view())
        c("hide")
        self.assertEqual(len(self.view()["graph"]), 4)

    def test_free_urgent_intake_requires_owner_action_and_does_not_override_pause(self):
        self.free()
        c = self.click
        c("pause")
        self.operations()
        c("urgent", "[1] Self", status="refused")
        event = c("urgent", "Restore service")
        self.assertEqual(w.command(self.team.path, event), {"status": "applied"})
        self.assertTrue(self.task(1)["urgent"])
        self.assertEqual(self.task(1)["admitted"], event["revision"] + 1)
        self.assertEqual(self.team.step()["status"], "paused")
        self.assertFalse(self.owner.requests)
        c("home")
        c("phases")
        c("close")
        c("resume")
        self.operations()
        self.assertNotIn("urgent", self.offers())
        self.assertEqual(self.team.state("done")["completed"], 1)

    def test_inbox_serializes_questions_and_recovers_lost_reply_without_resending(self):
        self.owner.votes.update({"consult-0-1": 2, "consult-0-2": 1})
        self.owner.after = "consult-0-1"
        self.inbox()
        self.click("question", "Is the branch ready?")
        self.click("inbox")
        self.click("question", "Do we need tests?")
        with self.assertRaises(base.LostReply):
            for _ in range(5):
                self.team.step()
        self.assertNotIn("consult-0-2", self.owner.requests)
        w.migrate(self.team.path, {"from": 1, "to": 2})
        self.team.state("draft")
        self.assertEqual(list(self.owner.requests), ["start-1", "consult-0-1", "consult-0-2"])
        self.assertIn({"label": "Lead reply", "value": "Yes"}, self.view()["rows"])
        self.click("ack")
        self.click("ack", status="refused")
        self.click("inbox")
        self.click("letter", "1")
        self.assertIn({"label": "Lead reply", "value": "No"}, self.view()["rows"])
        self.assertNotIn("allow", self.offers())
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])

    def test_missing_consultation_receipt_blocks_new_dispatch(self):
        self.inbox()
        self.click("question", "Ready?")
        self.owner.before = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.team.until(lambda _: False, limit=4)
        self.assertIn("Missing reserved receipt", self.team.state("blocked")["reason"])
        self.click("inbox")
        self.assertNotIn("question", self.offers())
        self.assertEqual(list(self.owner.requests), ["start-1"])
        self.assertEqual(self.team.step()["pending"], ["consult-0-1"])

    def test_draft_addition_requires_exact_approval_and_never_approves_the_phase(self):
        self.owner.votes["consult-0-1"] = 2
        self.click("add", "Write help")
        self.inbox()
        self.click("propose", "[1] Check links")
        self.team.state("draft")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(1,)])
        self.assertIn("Urgent", str(self.view()))
        request = self.click("allow")
        self.assertEqual(w.command(self.team.path, request), {"status": "applied"})
        self.click("allow", status="refused")
        self.assertTrue(self.task(2)["urgent"])
        self.assertEqual(self.task(2)["deps"], [1])
        self.assertEqual(self.team.step()["status"], "draft")
        self.assertEqual(list(self.owner.requests), ["start-1", "consult-0-1"])
        self.click("home")
        self.click("approve")
        self.assertEqual(self.team.state("done")["completed"], 2)

    def test_free_addition_is_approved_only_during_the_same_open_phase(self):
        self.free()
        self.inbox()
        self.click("propose", "Handle ticket")
        self.team.state("open")
        self.click("allow")
        self.assertIn("admitted", self.task(1))
        self.team.state("open")
        self.click("inbox")
        self.click("propose", "Second ticket")
        self.team.state("open")
        self.click("home")
        self.click("phases")
        self.click("close")
        self.inbox()
        self.assertNotIn("propose", self.offers())
        self.click("letter", "2")
        self.assertNotIn("allow", self.offers())
        self.click("deny", "Stream ended")
        self.assertIn("Stream ended", str(self.view()))
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(1,)])

    def test_running_standard_addition_needs_one_exact_approval_even_after_auto_release(self):
        self.running_standard(auto=True)
        self.owner.votes["consult-0-1"] = 2
        self.inbox()
        self.click("propose", "[2] Self", status="refused")
        self.assertEqual(self.sql("PRAGMA user_version"), [(2201,)])
        self.click("propose", "[1] Check links")
        self.assertEqual(self.sql("PRAGMA user_version"), [(2401,)])
        self.team.until(lambda _: "allow" in self.offers())
        self.assertEqual(self.team.step()["total"], 1)
        self.assertIn("Standard phase", str(self.view()))
        self.assertIn("Urgent", str(self.view()))
        event = self.click("allow")
        self.assertEqual(w.command(self.team.path, event), {"status": "applied"})
        self.click("allow", status="refused")
        task = self.task(2)
        self.assertEqual((task["phase"], task["deps"], task["text"]), (1, [1], "Check links"))
        self.assertEqual(task["admitted"], event["revision"] + 1)
        self.assertTrue(task["urgent"])
        self.assertNotIn("auto", task)
        self.click("home")
        self.click("open", "2")
        self.assertIn("Standard phase 1", str(self.view()))
        self.assertEqual(self.team.step()["pending"], ["work-1-1"])
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["completed"], 2)
        runs = list(self.owner.requests)
        self.assertLess(runs.index("review-1-1"), runs.index("work-2-1"))

    def test_standard_proposal_stays_with_its_release_across_free_navigation(self):
        self.running_standard()
        c = self.click
        c("phases")
        c("extend", "Later stream")
        c("phases")
        c("mode")
        c("auto", "2")
        c("select", "1")
        self.inbox()
        c("propose", "Independent work")
        self.team.until(lambda _: "allow" in self.offers())
        c("home")
        c("phases")
        c("select", "2")
        self.inbox()
        c("letter", "1")
        c("allow")
        self.assertEqual(self.task(2)["phase"], 1)
        self.assertEqual(self.team.until(lambda r: r["completed"] == 1)["pending"], ["work-1-1"])
        c("home")
        c("phases")
        c("select", "1")
        c("phases")
        c("urgent-phase", "Separate urgent work")
        self.inbox()
        self.assertNotIn("propose", self.offers())
        c("propose", "Change an urgent release", status="refused")

    def pending_final_review(self):
        self.owner.hold.add("review-1-1")
        self.click("add", "Finish the documentation")
        self.click("approve")
        self.team.until(lambda _: "review-1-1" in self.owner.requests)
        self.inbox()
        self.click("propose", "Late suggestion")

    def test_standard_completion_before_lead_start_spends_no_operations(self):
        self.pending_final_review()
        before = set(self.owner.requests)
        self.owner.replies["review-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["effects"], len(before))
        self.assertEqual(set(self.owner.requests), before)
        self.assertIn("Standard phase finished", str(self.view()))
        self.assertNotIn("allow", self.offers())

    def test_standard_deferral_explains_the_budget_without_starting_the_lead(self):
        self.pending_final_review()
        before = set(self.owner.requests)
        with patch.object(w, "EFFECTS", len(before) + 1):
            self.team.step()
            self.assertIn("Not enough operations", str(self.view()))
        self.assertNotIn("Standard phase finished", str(self.view()))
        self.assertEqual(set(self.owner.requests), before)

    def test_standard_completion_after_lead_start_spends_no_send(self):
        self.pending_final_review()
        self.team.until(lambda _: "start-1" in self.owner.requests)
        before = set(self.owner.requests)
        self.owner.replies["review-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["effects"], len(before))
        self.assertEqual(set(self.owner.requests), before)
        self.assertIn("Standard phase finished", str(self.view()))

    def test_team_reminders_must_be_off_for_initial_whole_plan_approval(self):
        self.click("add", "First")
        self.click("phases")
        self.click("extend", "After review")
        self.click("add", "Second")
        self.assertIn("review-plan", self.offers())
        self.inbox()
        self.click("timers")
        self.click("follow", "10")
        self.click("home")
        self.assertNotIn("review-plan", self.offers())
        self.inbox()
        self.click("timers")
        self.click("stop")
        self.click("home")
        self.assertIn("review-plan", self.offers())

    def test_standard_completion_retires_both_the_offer_and_the_ready_proposal(self):
        self.running_standard()
        self.inbox()
        self.click("propose", "Too late")
        self.team.until(lambda _: "allow" in self.offers())
        event = self.team.form("allow")
        self.owner.replies["work-1-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual(w.command(self.team.path, event), {"status": "stale"})
        self.click("allow", status="refused")
        self.click("deny", "Finished")
        self.click("inbox")
        self.click("propose", "Reopen", status="refused")
        self.assertEqual(self.team.step()["total"], 1)

    def test_standard_proposal_checks_combined_capacity_then_rechecks_on_approval(self):
        self.running_standard()
        self.inbox()
        # Two worker starts, two sends, two reviews sharing one start,
        # plus a Lead start and send. Either addition alone would fit.
        with patch.object(w, "EFFECTS", 8):
            self.assertIn("question", self.offers())
            self.click("propose", "Another task", status="refused")
        with patch.object(w, "EFFECTS", 9):
            self.click("propose", "Another task")
            self.team.until(lambda _: "allow" in self.offers())
            self.click("inbox")
            self.click("question", "Should we keep the current scope?")
            self.team.until(lambda _: "ack" in self.offers())
            self.click("inbox")
            self.click("letter", "1")
            self.click("allow", status="refused")
            self.assertEqual(self.team.step()["total"], 1)

    def test_standard_proposal_rechecks_operator_and_pipeline_before_approval(self):
        self.running_standard()
        c = self.click
        c("designer")
        c("catalog")
        c("default", "release")
        c("home")
        self.inbox()
        c("propose", "Build package", base.PAGE, status="refused")
        c("propose", "Build package")
        self.team.until(lambda _: "allow" in self.offers())
        c("allow", location=base.PAGE, status="refused")
        c("home")
        c("designer")
        c("catalog")
        c("default", "docs")
        c("home")
        self.inbox()
        c("letter", "1")
        c("allow", status="refused")
        self.assertEqual(self.team.step()["total"], 1)

    def test_recreated_draft_invalidates_a_lead_pipeline_suggestion(self):
        c = self.click
        c("add", "Draft change")
        self.inbox()
        c("assess", "1")
        self.team.state("draft")
        self.assertIn("allow", self.offers())
        c("home")
        c("open", "1")
        c("settings")
        c("remove", "1")
        c("add", "Draft change")
        self.inbox()
        c("letter", "1")
        c("allow", status="refused")
        c("deny", "Replaced")
        c("inbox")
        c("assess", "1")
        self.team.state("draft")
        c("allow")
        self.assertEqual(self.task(1)["pipeline"], "code")
        self.assertFalse(self.sql("SELECT * FROM attempt"))

    def test_exhausted_rounds_need_both_lead_advice_and_person_for_inbox_retry(self):
        c = self.click
        c("add", "Correct glossary")
        c("open", "1")
        c("settings")
        c("rounds", "1")
        c("home")
        self.owner.votes["review-1-1"] = 3
        c("approve")
        self.team.state("blocked")
        self.inbox()
        c("assess", "1")
        self.team.state("blocked")
        self.assertNotIn("work-1-2", self.owner.requests)
        c("allow")
        self.team.state("done")
        self.assertIn("Lead requested another attempt", self.owner.requests["work-1-2"]["text"])
        self.assertEqual(self.sql("SELECT ordinal,state FROM attempt ORDER BY ordinal"),
                         [(1, "held"), (2, "accepted")])

    def test_time_budgets_are_advisory_and_each_notice_requires_an_explicit_action(self):
        with patch.object(w, "now", return_value=1000) as clock:
            self.owner.hold.add("work-1-1")
            self.click("add", "Long-running ticket")
            self.click("approve")
            self.team.until(lambda r: "work-1-1" in r["pending"])
            self.operations()
            self.click("budgets")
            self.click("limit", "2 1")
            self.click("limit", "2 0x10", status="refused")
            self.assertNotIn("inform", self.offers())
            clock.return_value = 1060
            self.assertIn("Reached", str(self.view()))
            self.team.step()
            self.assertNotIn("start-1", self.owner.requests)
            self.click("inform", "2")
            self.click("inform", "2", status="refused")
            self.click("limit", "2 1", status="refused")
            self.team.until(lambda _: "consult-0-1" in self.owner.requests)
            self.assertIn("reached its 1 minute", self.owner.requests["consult-0-1"]["text"])
            self.assertIn("work-1-1", self.team.step()["pending"])
            self.owner.replies["work-1-1"]["result"] = 1
            self.team.state("done")
            self.click("limit", "2 0")
            self.assertNotIn("Reached", str(self.view()))
            self.assertNotIn("consult-0-2", self.owner.requests)

    def test_inbox_is_bounded_stalled_requests_are_visible_and_invalid_answers_do_not_apply(self):
        self.owner.votes.update({"consult-0-1": True, "consult-0-2": 999, "consult-0-3": 0})
        self.inbox()
        with patch.object(w, "now", return_value=1000) as clock:
            for i in range(w.INBOX_LIMIT):
                self.click("question", f"Question {i}?")
                self.click("inbox")
            clock.return_value = 2200
            self.assertIn("20 min or more", str(self.view()))
            self.assertNotIn("question", self.offers())
            self.click("next")
            self.click("prev")
            self.team.state("draft")
        for n in ("1", "2", "3"):
            self.click("letter", n)
            self.assertNotIn("allow", self.offers())
            self.assertNotIn("ack", self.offers())
            self.click("inbox")
        self.assertEqual(len(self.owner.requests), w.INBOX_LIMIT + 1)
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])


if __name__ == "__main__":
    unittest.main()
