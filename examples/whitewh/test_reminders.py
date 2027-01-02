"""An explicitly deferred Lead question can be revisited without retrying its delivery."""

import json
import unittest
from unittest.mock import patch

import test_whitewh as base
import whitewh as w


class Reminder(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.click, self.step, self.port = self.app.click, self.app.step, self.app.owner
        self.clock = 100000
        mock = patch.object(w, "now", lambda: self.clock)
        mock.start()
        self.addCleanup(mock.stop)
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")
        self.click("workflow")
        self.click("operations")
        self.click("inbox")

    def state(self):
        return json.loads(self.app.sql("SELECT data FROM team")[0][0])

    def defer(self, vote=0):
        self.port.votes["consult-0-1"] = vote
        self.click("question", "Is the result ready?")
        self.app.state("open")
        self.assertEqual(len(self.port.requests), 2)

    def test_explicit_defer_has_no_timer_by_default(self):
        self.defer()
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.assertIn("remind", self.app.offers())
        for value in ("0", "61", "-1", "5.5"):
            self.click("remind", value, status="refused")
        self.assertEqual(len(self.port.requests), 2)

    def test_an_answer_cannot_arm_a_timer(self):
        self.defer(2)
        self.assertNotIn("remind", self.app.offers())

    def timers(self, delay="1"):
        self.click("timers")
        self.click("follow", delay)
        self.click("inbox")

    def test_team_policy_only_follows_new_questions_and_rotates_after_another_deferral(self):
        self.defer()
        self.click("inbox")
        self.timers()
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        for n in (2, 3):
            self.port.votes[f"consult-0-{n}"] = 0
            self.click("question", f"Ready for {n}?")
            self.assertEqual(self.app.state("open")["wake"], self.clock + 60)
            self.assertNotIn("remind", self.app.offers())
            self.click("inbox")
        self.port.votes["consult-0-4"] = 0
        for n, original, wait in ((4, 2, 60), (5, 3, 120), (6, 2, 240)):
            self.clock += wait - 1
            self.assertEqual(self.step()["wake"], self.clock + 1)
            self.clock += 1
            self.app.state("open")
            sent = self.port.requests[f"consult-0-{n}"]
            self.assertEqual(sent["session"], self.port.handles[0])
            self.assertIn(f"for #{original}.", sent["text"])
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.assertEqual(len(self.port.requests), 7)

    def test_team_followups_stop_on_pause_migration_or_cancellation(self):
        self.timers()
        self.defer()
        self.click("inbox")
        self.click("timers")
        self.click("stop")
        self.click("inbox")
        self.timers()
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(2401,)])
        self.click("home")
        self.click("pause")
        self.click("resume")
        self.assertNotIn("followups", self.state())
        for action in ("workflow", "operations", "inbox"):
            self.click(action)
        self.timers()
        w.migrate(self.app.path, {"from": 1, "to": 2})
        self.assertNotIn("followups", self.state())
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(2402,)])
        self.assertEqual(len(self.port.requests), 2)

    def test_team_followups_after_downtime_never_repeat_an_unknown_delivery(self):
        self.timers("10")
        self.defer()
        self.clock += 86400
        key = "consult-0-2"
        self.port.after = key
        with self.assertRaises(base.LostReply):
            self.step()
        self.port.unknown = key
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.port.unknown = None
        self.assertNotIn("wake", self.app.state("open"))
        self.assertEqual(len(self.port.requests), 3)

    def test_team_timer_never_follows_a_proposal_or_an_unanswered_request(self):
        self.timers()
        self.port.votes["consult-0-1"] = 0
        self.click("propose", "New idea")
        self.assertNotIn("wake", self.app.state("open"))
        self.click("inbox")
        self.port.hold.add("consult-0-2")
        self.click("question", "Is it ready?")
        self.app.until(lambda r: "consult-0-2" in self.port.requests)
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.assertEqual(len(self.port.requests), 3)

    def test_desktop_editor_supports_full_question_and_one_minute_delay(self):
        screen = dict(base.SOURCE_PAGE, features=["input.choices/1", "input.edit/1"])
        def action(key):
            return next(a for a in self.app.view(screen)["actions"] if a["id"] == key)
        self.assertEqual(action("question")["edit"], {"initial": "", "max": 160})
        self.port.votes["consult-0-1"] = 0
        self.click("question", "q" * 160, screen)
        self.app.state("open")
        self.assertEqual(action("remind")["edit"], {"initial": "10", "max": 2})
        self.click("remind", "1", screen)
        self.clock += 60
        self.app.state("open")
        self.assertIn("q" * 160, self.port.requests["consult-0-2"]["text"])

    def test_completed_standard_team_waits_for_an_armed_timer_in_the_launcher(self):
        app = base.WhiteWh()
        app.setUp()
        self.addCleanup(app.doCleanups)
        app.click("add", "Review the local note")
        app.use(1, "none")
        app.click("approve")
        app.state("done")
        app.click("workflow")
        app.click("operations")
        app.click("inbox")
        app.owner.votes["consult-0-1"] = 0
        app.click("question", "Is it ready?")
        app.state("done")
        app.click("remind", "1")
        report = app.step()
        self.assertEqual((report["status"], report["wake"]), ("parked", self.clock + 60))
        self.clock += 60
        self.assertNotIn("wake", app.state("done"))
        self.assertIn("consult-0-2", app.owner.requests)

    def test_schema_round_trip_disarms_and_preserves_receipts_and_text_capability(self):
        self.defer()
        self.click("remind", "1")
        version = lambda: self.app.sql("PRAGMA user_version")[0][0]
        self.assertEqual(version(), 2001)
        w.migrate(self.app.path, {"from": 1, "to": 2})
        self.assertEqual(version(), 2002)
        self.assertNotIn("reminder", self.state())
        with patch.object(w, "RESULT_TEXT_BYTES", 384):
            self.click("remind", "1")
            self.assertEqual(version(), 2102)
            w.migrate(self.app.path, {"from": 2, "to": 1})
            self.assertTrue(w.has_text(version()))
            self.assertEqual(version(), 2101)
            self.clock += 86400
            self.assertNotIn("wake", self.step())
            self.assertNotIn("reminder", self.state())
            self.assertEqual(len(self.port.requests), 2)

    def test_backoff_four_followups_and_no_catchup(self):
        self.defer()
        self.click("remind", "10")
        for idx, delay in enumerate((10, 20, 40, 60), 2):
            key = f"consult-0-{idx}"
            self.port.votes[key] = 0
            self.clock += 60 * delay - 1
            self.assertEqual(self.step()["wake"], self.clock + 1)
            self.assertNotIn(key, self.port.requests)
            self.clock += 200 if idx == 2 else 1
            self.step()
            self.assertIn(f"Reminder {idx-1} for #1.", self.port.requests[key]["text"])
            self.assertEqual(self.port.requests[key]["session"], self.port.handles[0])
            self.app.state("open")
        self.clock += 86400
        self.assertNotIn("wake", self.step())
        self.assertNotIn("remind", self.app.offers())
        self.assertEqual(len(self.port.requests), 6)

    def test_confirmed_answer_terminates_chain_and_keeps_old_history(self):
        self.defer()
        self.click("remind", "10")
        self.clock += 600
        self.app.state("open")
        self.assertNotIn("reminder", self.state())
        original, followup = self.state()["inbox"]
        self.assertEqual(original["state"], "deferred")
        self.assertEqual(followup["choice"], "Yes")
        self.assertNotIn("remind", self.app.offers())

    def test_durable_reservation_with_lost_receipt_is_never_reissued(self):
        self.defer()
        self.click("remind", "10")
        self.clock += 600
        key = "consult-0-2"
        self.port.after = key
        with self.assertRaises(base.LostReply):
            self.step()
        self.port.unknown = key
        self.clock += 7200
        self.assertNotIn("wake", self.step())
        self.click("disarm")
        self.port.unknown = None
        self.app.state("open")
        self.assertEqual(len(self.port.requests), 3)
        self.assertEqual(self.state()["inbox"][-1]["choice"], "Yes")

    def test_pause_or_stop_withdraws_permission(self):
        self.defer()
        self.click("remind", "1")
        self.click("disarm")
        self.clock += 60
        self.assertNotIn("wake", self.step())
        self.click("remind", "1")
        self.click("home")
        self.click("pause")
        self.clock += 120
        self.click("resume")
        self.assertNotIn("wake", self.step())
        self.assertEqual(len(self.port.requests), 2)

    def test_inbox_activity_resets_delay_and_can_never_spend_the_work_budget(self):
        self.defer()
        self.click("remind", "10")
        self.port.votes["consult-0-2"] = 0
        self.clock += 600
        self.app.state("open")
        self.clock += 15
        self.click("inbox")
        self.click("question", "Another question?")
        self.assertEqual(self.app.state("open")["wake"], self.clock + 600)
        with w.store(self.app.path) as db:
            p = w.Project(db)
            p.meta["effects"] = 128
            p.save()
        self.clock += 600
        self.assertNotIn("wake", self.step())
        self.assertEqual(len(self.port.requests), 4)
