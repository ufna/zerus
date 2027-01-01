"""One owner-delegated correction through the existing deterministic Lead inbox."""
import json
import unittest
from unittest.mock import patch

import test_whitewh as base
import whitewh as w


class Escalation(unittest.TestCase):
    def setUp(self):
        self.new_team()

    def new_team(self):
        self.app = app = base.WhiteWh()
        app.setUp()
        self.addCleanup(app.doCleanups)
        self.click, self.sql, self.owner = app.click, app.sql, app.owner

    def plan(self, pipeline="docs", limit="1 lead", author="2", title="Restore filters"):
        c = self.click
        c("add", title)
        c("open", "1")
        c("pipeline", pipeline)
        c("assign", author)
        c("settings")
        c("rounds", limit)
        c("home")
        c("approve")
        self.owner.votes["review-1-1"] = 3

    def letters(self):
        return json.loads(self.sql("SELECT data FROM team")[0][0]).get("inbox", [])

    def test_explicit_decision_does_not_replace_later_checks(self):
        self.plan("code", "1 decide")
        self.owner.votes["consult-0-1"] = 8
        self.assertEqual(self.app.state("done")["completed"], 1)
        self.assertEqual(self.sql("SELECT id,state FROM stage_run WHERE kind NOT IN ('start','work') "
                                  "ORDER BY rowid"), [("review-1-1", "failed"), ("consult-0-1", "confirmed"),
                                                      ("test-1-1", "passed"), ("lead-1-1", "passed")])
        self.assertEqual(self.sql("PRAGMA user_version"), [(2201,)])
        self.assertEqual(self.letters()[0]["choice"], "Accept returned stage")

    def test_direct_docs_acceptance_requires_explicit_delegation(self):
        self.plan(limit="1 lead")
        self.owner.votes["consult-0-1"] = 8
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.new_team()
        self.plan(limit="1 decide")
        self.owner.votes["consult-0-1"] = 8
        self.owner.after = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        self.assertEqual(self.app.state("done")["completed"], 1)
        self.assertEqual(self.sql("SELECT state FROM attempt"), [("accepted",)])
        self.assertEqual(len(self.letters()), 1)

    def test_no_decision_permission_for_a_measured_release(self):
        self.click("add", "Ship it")
        self.click("open", "1")
        self.click("pipeline", "release")
        self.click("settings")
        self.click("rounds", "1 decide", status="refused")

    def test_pause_fences_even_a_late_accept(self):
        self.plan(limit="1 decide")
        self.owner.hold.add("consult-0-1")
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        self.click("pause")
        self.click("resume")
        self.owner.replies["consult-0-1"]["result"] = 8
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertEqual(self.letters()[0]["state"], "deferred")

    def test_explicit_option_and_ordinary_limit_restore_owner_hold(self):
        c = self.click
        c("add", "Revise checks")
        c("open", "1")
        c("settings")
        for value in ("0 lead", "6 lead", "02 lead", "1  lead", "1 retry"):
            c("rounds", value, status="refused")
        self.assertEqual(self.sql("PRAGMA user_version"), [(1,)])
        c("rounds", "1 lead")
        self.assertEqual(self.sql("PRAGMA user_version"), [(501,)])
        c("rounds", "1")
        c("home")
        c("approve")
        self.owner.votes["review-1-1"] = 4
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertFalse(self.letters())

    def test_review_and_test_history_restarts_entire_pipeline_once(self):
        self.plan("code", "2 lead")
        self.owner.votes["test-1-2"] = 4
        result = self.app.state("done")
        self.assertEqual(result["returns"], 2)
        reqs = self.owner.requests
        self.assertIn("review gaps, test failures", reqs["consult-0-1"]["text"])
        self.assertIn("Fix test failing tests", reqs["work-1-3"]["text"])
        self.assertEqual([k for k in reqs if k.endswith("-1-3")],
                         ["work-1-3", "review-1-3", "test-1-3", "lead-1-3"])
        self.assertEqual(self.letters()[0]["state"], "applied")
        self.assertEqual(self.sql("SELECT state FROM attempt ORDER BY ordinal"),
                         [("returned",), ("held",), ("accepted",)])

    def test_five_returns_and_full_title_fit_one_message_no_escalation_loop(self):
        self.plan(limit="5 lead", title="é" * 54)
        for i in range(1, 7):
            self.owner.votes[f"review-1-{i}"] = 4
        self.assertEqual(self.app.state("blocked")["returns"], 6)
        self.assertEqual(len(self.letters()), 1)
        wire = self.owner.requests["consult-0-1"]["text"]
        self.assertLessEqual(len(wire.encode()), 256)
        self.assertEqual(wire.count("review failures"), 5)
        self.assertNotIn("work-1-7", self.owner.requests)
        self.click("open", "1")
        self.assertIn("retry", self.app.offers())

    def test_declined_and_invalid_answers_do_not_retry(self):
        for index, value in enumerate((0, 2, True, 99)):
            with self.subTest(value=value):
                if index:
                    self.new_team()
                self.plan()
                self.owner.votes["consult-0-1"] = value
                self.assertEqual(self.app.state("blocked")["held"], [1])
                self.assertNotIn("work-1-2", self.owner.requests)
                self.assertNotEqual(self.letters()[0]["state"], "ready")

    def test_refused_consultation_and_unknown_receipt(self):
        self.plan()
        self.owner.reject["consult-0-1"] = "denied"
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        self.owner.unknown = "consult-0-1"
        self.click("open", "1")
        self.assertNotIn("retry", self.app.offers())
        self.assertNotIn("assign", self.app.offers())
        for _ in range(2):
            self.assertEqual(self.app.step()["pending"], ["consult-0-1"])
        self.owner.unknown = None
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertEqual(self.letters()[0]["state"], "failed")
        self.assertNotIn("work-1-2", self.owner.requests)

    def test_crash_after_delivery_recovers_exact_request_and_one_correction(self):
        self.plan()
        self.owner.after = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT id,state FROM stage_run WHERE kind='consult'"),
                         [("consult-0-1", "confirmed")])
        self.assertEqual(len(self.letters()), 1)
        self.assertIn("review-1-2", self.owner.requests)

    def test_crash_before_delivery_never_resends_or_unlocks_retry(self):
        self.plan()
        self.owner.before = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        self.owner.before = None
        for _ in range(3):
            self.assertIn("Missing reserved", self.app.state("blocked")["reason"])
        self.assertNotIn("consult-0-1", self.owner.requests)
        self.click("open", "1")
        self.assertNotIn("retry", self.app.offers())

    def test_pause_even_if_resumed_withdraws_pending_choice(self):
        self.plan()
        self.owner.hold.add("consult-0-1")
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        self.click("pause")
        self.click("resume")
        self.owner.replies["consult-0-1"]["result"] = 1
        self.app.state("blocked")
        self.assertEqual(self.letters()[0]["state"], "deferred")
        self.assertNotIn("work-1-2", self.owner.requests)
        self.click("open", "1")
        self.assertIn("retry", self.app.offers())

    def test_pause_during_start_cannot_send_after_resume(self):
        self.plan()
        self.app.until(lambda r: "start-1" in r["pending"])
        self.click("pause")
        self.click("resume")
        self.app.state("blocked")
        self.assertNotIn("consult-0-1", self.owner.requests)

    def test_budget_counts_consultation_first_start_and_whole_correction(self):
        self.plan()
        with patch.object(w, "EFFECTS", 7):
            self.app.state("blocked")
        self.assertNotIn("start-1", self.owner.requests)
        self.assertFalse(self.letters())

    def test_author_cannot_escalate_to_self(self):
        self.plan(author="1")
        self.app.state("blocked")
        self.assertFalse(self.letters())

    def test_changed_and_restored_roster_does_not_restore_delegation(self):
        self.plan()
        self.owner.hold.add("consult-0-1")
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        self.click("designer")
        self.click("members")
        self.click("role", "4 Release review")
        self.click("role", "4 Reviewer")
        self.owner.replies["consult-0-1"]["result"] = 1
        self.app.state("blocked")
        self.assertNotIn("work-1-2", self.owner.requests)
        self.assertEqual(self.letters()[0]["state"], "deferred")

    def test_manual_restart_and_prior_hold_do_not_count_as_a_chain(self):
        self.plan(limit="2 lead")
        self.owner.votes.update({"review-1-1": 2, "review-1-2": 5})
        self.app.state("blocked")
        self.click("open", "1")
        self.click("retry", "Inspect filters")
        self.app.state("blocked")
        self.assertFalse(self.letters())

    def test_different_lead_route_and_unavailable_slot_never_auto_retry(self):
        self.plan("code")
        with w.store(self.app.path) as db:
            p = w.Project(db)
            p.tasks[1]["routes"][2] = 3
            p.save()
        self.app.state("blocked")
        self.assertFalse(self.letters())
        self.new_team()
        self.plan()
        self.owner.reject["start-1"] = "denied"
        self.app.state("blocked")
        self.assertNotIn("consult-0-1", self.owner.requests)
        self.assertEqual(self.letters()[0]["state"], "failed")

    def test_inbox_limit_keeps_review_held(self):
        self.plan()
        with patch.object(w, "INBOX_LIMIT", 0):
            self.app.state("blocked")
        self.assertFalse(self.letters())
        self.assertNotIn("start-1", self.owner.requests)

    def test_build_lead_and_land_still_required_after_return(self):
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("home")
        self.plan("publish")
        gate = self.app.state("build")
        self.assertEqual(gate["build_attempt"], 2)
        self.assertNotIn("lead-1-2", self.owner.requests)
        self.assertEqual(w.notify(self.app.path, dict(request=base.token(), value=gate["ticket"] + " pass " + "a"*64)),
                         {"status": "applied"})
        landing = self.app.state("waiting")
        self.assertEqual(landing["gate"], "land")
        self.assertEqual(landing["completed"], 0)
        self.assertIn("lead-1-2", self.owner.requests)
        self.assertNotEqual(gate["ticket"], landing["ticket"])
        self.assertEqual(w.notify(self.app.path, dict(request=base.token(), value=gate["ticket"] + " pass " + "a"*64)),
                         {"status": "stale"})
        self.assertEqual(w.notify(self.app.path, dict(request=base.token(),
            value=f"land {landing['ticket']} confirmed " + "b"*64)), {"status": "applied"})
        self.app.state("done")

    def test_manual_gate_failure_never_goes_to_lead(self):
        self.plan("desktop")
        self.owner.votes.clear()
        self.app.state("waiting")
        self.click("workflow")
        self.click("waiting")
        self.click("fail", "a" * 64)
        self.app.state("blocked")
        self.assertFalse(self.letters())

    def test_baseline_requires_file_inspection_instead_of_escalation(self):
        self.plan("release")
        event = dict(request=base.token(), value="baseline 1 1 " + "b"*64 + " lib/a src/b")
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})
        self.app.state("blocked")
        self.assertFalse(self.letters())

    def test_scoped_retry_waits_for_a_new_file_decision_on_both_paths(self):
        for advice in (False, True):
            with self.subTest(advice=advice):
                self.new_team()
                self.plan("release", "1")
                def files(number):
                    return w.notify(self.app.path, dict(request=base.token(), value=(
                        f"baseline 1 {number} " + "c"*64 + " a.h b.h")))
                self.assertEqual(files(1)["status"], "applied")
                self.app.state("blocked")
                if advice:
                    self.click("workflow")
                    self.click("operations")
                    self.click("inbox")
                    self.click("assess", "1")
                    self.app.state("blocked")
                    self.assertIn("file review", str(self.app.view()))
                    self.click("allow")
                else:
                    self.click("open", "1")
                    self.click("retry", "Correct files")
                self.assertEqual(self.app.state("blocked")["held"], [1])
                self.assertNotIn("work-1-2", self.owner.requests)
                self.assertEqual(self.sql("PRAGMA user_version"), [(501,)])
                self.assertEqual(files(1)["status"], "stale")
                self.assertEqual(files(2)["status"], "applied")
                self.app.state("build")
                self.assertIn("Edit only a.h. Prior edits at approval in b.h", self.owner.requests["work-1-2"]["text"])


if __name__ == "__main__":
    unittest.main()
