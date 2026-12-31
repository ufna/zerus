"""One-shot time alerts through the public guest API and a private receipt journal."""

import json
import unittest
from unittest.mock import patch

import test_roster
import test_whitewh as base
import whitewh as w


class Budget(unittest.TestCase):
    def setUp(self):
        self.team = base.WhiteWh()
        self.team.setUp()
        self.addCleanup(self.team.doCleanups)
        self.click, self.step, self.sql = self.team.click, self.team.step, self.team.sql
        self.owner = self.team.owner
        clock = patch.object(w, "now", return_value=1000)
        self.clock = clock.start()
        self.addCleanup(clock.stop)

    def meta(self):
        return json.loads(self.sql("SELECT data FROM team")[0][0])

    def budgets(self):
        self.click("workflow")
        self.click("operations")
        self.click("budgets")

    def running(self, pipeline="none", count=1, automatic=True):
        for i in range(1, count + 1):
            self.click("add", f"Task {i}")
            self.team.use(i, pipeline)
            self.owner.hold.add(f"work-{i}-1")
        self.click("approve")
        self.team.until(lambda r: set(r["pending"]) == self.owner.hold)
        self.budgets()
        for i in range(2, 2 + count):
            self.click("limit", f"{i} 1" + (" auto" if automatic else ""))
        self.clock.return_value += 60

    def complete(self, result=1):
        for key in self.owner.hold:
            self.owner.replies[key]["result"] = result

    def test_manual_checkpoint_and_old_request_survive_opt_in_and_index_rollback(self):
        self.running(automatic=False)
        self.assertEqual(self.sql("PRAGMA user_version"), [(101,)])
        old = self.team.form("limit", "2 1 auto")
        for value in ("0 1 auto", "2 0 auto", "2 1  auto", "2 1 AUTO", "2 1441 auto", "2 auto"):
            self.click("limit", value, status="refused")
        self.complete()
        self.team.state("done")
        self.assertNotIn("start-1", self.owner.requests)
        self.assertEqual(w.command(self.team.path, old), {"status": "stale"})
        self.click("inform", "2")
        self.assertEqual(self.sql("PRAGMA user_version"), [(101,)])
        w.migrate(self.team.path, {"from": 1, "to": 2})
        event = self.click("limit", "2 1 auto")
        self.assertEqual(self.sql("PRAGMA user_version"), [(702,)])
        self.assertEqual(w.command(self.team.path, event), {"status": "applied"})
        self.click("limit", "2 1 auto", status="refused")
        self.click("limit", "2 1")
        self.click("limit", "2 1 auto")
        w.migrate(self.team.path, {"from": 2, "to": 1})
        self.assertEqual(self.sql("PRAGMA user_version"), [(701,)])
        self.team.state("done")
        self.assertEqual(len(self.meta()["inbox"]), 1)
        self.assertEqual(self.meta()["budgets"]["2"]["notice"], 1)
        self.assertNotIn("inform", self.team.offers())

    def test_elapsed_threshold_read_only_views_and_explicit_new_limit(self):
        self.running()
        self.clock.return_value -= 1
        self.step()
        self.assertNotIn("start-1", self.owner.requests)
        self.clock.return_value += 1
        before = self.meta()
        self.assertIn("Auto  /  Reached", str(self.team.view()))
        self.assertLessEqual(len(self.team.offers()), 4)
        self.assertEqual(before, self.meta())
        self.step()
        self.assertIn("start-1", self.owner.requests)
        self.assertEqual(self.meta()["budgets"]["2"]["notice"], 1)
        self.click("inform", "2", status="refused")
        self.team.until(lambda _: self.meta()["inbox"][0]["state"] == "answered")
        self.assertEqual(self.step()["pending"], ["work-1-1"])
        self.assertEqual(self.owner.requests["consult-0-1"]["session"], self.owner.handles[0])
        self.assertIn("Slot 2 reached its 1 minute", self.owner.requests["consult-0-1"]["text"])
        self.click("limit", "2 2 auto")
        self.clock.return_value += 60
        self.complete()
        self.assertEqual(self.step()["status"], "active")
        self.team.state("done")
        self.assertEqual(len(self.meta()["inbox"]), 2)
        self.click("limit", "2 0")
        self.assertEqual(self.meta()["budgets"], {})

    def test_opt_out_before_poll_is_manual(self):
        self.running()
        self.click("limit", "2 1")
        self.complete()
        self.team.state("done")
        self.assertNotIn("start-1", self.owner.requests)
        self.assertIn("inform", self.team.offers())

    def test_pause_until_resume_even_if_the_last_worker_finished(self):
        self.running()
        self.click("operations")
        self.click("home")
        self.click("pause")
        self.complete()
        self.assertEqual(self.step()["status"], "paused")
        self.assertNotIn("start-1", self.owner.requests)
        self.assertNotIn("inbox", self.meta())
        self.click("resume")
        self.team.state("done")
        self.assertIn("consult-0-1", self.owner.requests)

    def test_pause_after_a_new_lead_start_holds_only_the_unsent_message(self):
        self.running()
        self.complete()
        self.assertEqual(self.step()["pending"], ["start-1"])
        self.click("home")
        self.click("pause")
        self.assertEqual(self.step()["status"], "paused")
        self.assertNotIn("consult-0-1", self.owner.requests)
        self.click("resume")
        self.team.state("done")
        self.assertEqual(self.meta()["inbox"][0]["state"], "answered")

    def test_unknown_and_held_work_never_trigger_a_new_request(self):
        self.running()
        self.owner.unknown = "work-1-1"
        self.assertEqual(self.step()["status"], "active")
        self.assertEqual(self.owner.effects, 0)
        self.owner.unknown = None
        self.complete(2)
        self.assertEqual(self.step()["status"], "blocked")
        self.assertEqual(self.owner.effects, 0)
        self.assertNotIn("inbox", self.meta())

    def test_serial_slot_order_and_failed_lead_start_is_terminal(self):
        self.running(count=2)
        self.owner.reject["start-1"] = "stale"
        self.complete()
        self.team.state("done")
        self.assertEqual(self.meta()["inbox"][0]["state"], "failed")
        self.assertEqual(self.meta()["budgets"]["2"]["notice"], 1)
        self.assertNotIn("notice", self.meta()["budgets"]["3"])
        self.assertEqual(self.step()["status"], "done")
        self.assertEqual(self.owner.effects, 0)

    def test_simultaneous_limits_survive_lost_start_and_send_receipts(self):
        self.running(count=2)
        self.complete()
        self.owner.after = "start-1"
        with self.assertRaises(base.LostReply):
            self.step()
        self.assertEqual(self.meta()["budgets"]["2"]["notice"], 1)
        w.migrate(self.team.path, {"from": 1, "to": 2})
        self.owner.after = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.step()
        self.owner.unknown = "consult-0-1"
        self.step()
        self.assertEqual(self.owner.effects, 0)
        self.assertEqual(len(self.meta()["inbox"]), 1)
        self.owner.unknown = None
        w.migrate(self.team.path, {"from": 2, "to": 1})
        self.team.state("done")
        self.assertEqual([item["state"] for item in self.meta()["inbox"]], ["answered", "answered"])
        self.assertEqual([self.meta()["budgets"][s]["notice"] for s in ("2", "3")], [1, 2])
        self.assertIn("Slot 3 reached", self.owner.requests["consult-0-2"]["text"])
        self.assertEqual(self.sql("SELECT count(*) FROM stage_run WHERE kind='consult'"), [(2,)])

    def test_missing_send_blocks_without_replay(self):
        self.running()
        self.owner.before = "consult-0-1"
        with self.assertRaises(base.LostReply):
            self.team.state("done")
        self.owner.before = None
        for _ in range(2):
            self.assertEqual(self.step()["status"], "blocked")
            self.assertEqual(self.owner.effects, 0)
            self.assertNotIn("consult-0-1", self.owner.requests)
        self.assertNotIn("inform", self.team.offers())
        self.assertEqual(self.meta()["budgets"]["2"]["notice"], 1)

    def test_real_work_and_explicit_inbox_request_win_after_lead_start(self):
        self.running("docs")
        self.step()
        self.assertIn("start-1", self.owner.requests)
        self.click("inbox")
        self.click("question", "Is this plan clear?")
        self.complete()
        self.step()
        self.assertIn("start-4", self.owner.requests)
        self.team.state("done")
        order = list(self.owner.requests)
        self.assertLess(order.index("review-1-1"), order.index("consult-0-1"))
        self.assertLess(order.index("consult-0-2"), order.index("consult-0-1"))

    def test_lead_and_gate_needed_by_work_are_protected_until_final_receipt(self):
        self.running("desktop")
        self.step()
        self.assertNotIn("start-1", self.owner.requests)
        self.complete()
        self.team.state("waiting")
        self.assertNotIn("start-1", self.owner.requests)
        self.click("operations")
        self.click("workflow")
        self.click("waiting")
        self.click("pass", "a" * 64)
        self.team.until(lambda r: "lead-1-1" in r["pending"])
        last = self.step()
        self.assertEqual((last["status"], last["completed"], last["idle"]), ("active", 1, False))
        self.assertIn("consult-0-1", last["pending"])
        self.team.state("done")

    def test_full_inbox_cannot_consume_an_operation_or_hold_the_worker(self):
        self.running()
        self.click("operations")
        self.click("inbox")
        for i in range(w.INBOX_LIMIT):
            self.click("question", f"Question {i}?")
            self.click("inbox")
        self.complete()
        self.team.state("done")
        self.assertEqual(len(self.meta()["inbox"]), w.INBOX_LIMIT)
        self.assertNotIn("notice", self.meta()["budgets"]["2"])
        self.assertEqual(self.step()["status"], "done")
        self.assertEqual(self.owner.effects, 0)

    def test_one_pass_keeps_review_start_and_send_even_at_the_operation_limit(self):
        # Four operations are just enough for the worker and reviewer.
        with patch.object(w, "EFFECTS", 4):
            self.running("docs")
            self.step()
            self.assertNotIn("start-1", self.owner.requests)
            self.complete()
            self.assertEqual(self.team.state("done")["effects"], 4)
            self.assertIn("review-1-1", self.owner.requests)
            self.assertNotIn("notice", self.meta()["budgets"]["2"])
            self.assertFalse(self.meta()["error"])

    def test_paged_roster_observes_slot_fifteen_off_screen(self):
        module = test_roster.provider(16)
        with patch.object(base, "w", module), patch.object(module, "now", self.clock):
            self.owner.targets = [base.token() for _ in module.SLOTS]
            self.owner.handles = [base.token() for _ in module.SLOTS]
            self.click("add", "Long job")
            self.click("open", "1")
            self.click("assign", "15")
            self.click("pipeline", "none")
            self.click("home")
            self.owner.hold.add("work-1-1")
            self.click("approve")
            self.team.until(lambda r: "work-1-1" in r["pending"])
            self.budgets()
            self.click("next")
            self.click("limit", "15 1 auto")
            self.clock.return_value += 60
            self.assertEqual(set(self.team.offers()), {"prev", "limit", "inform", "operations"})
            self.click("prev")
            self.complete()
            self.team.state("done")
            self.assertIn("Slot 15 reached", self.owner.requests["consult-0-1"]["text"])


if __name__ == "__main__":
    unittest.main()
