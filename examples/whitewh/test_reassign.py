"""Fresh work after a terminal abandonment, using only private scripted sessions."""

import json
import unittest
from unittest.mock import patch

import test_roster
import test_whitewh as base
import whitewh as w


WORK = "work-1-1"
ABANDONED = {"status": "refused", "reason": "abandoned"}


class Reassign(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.owner, self.click, self.sql = self.app.owner, self.app.click, self.app.sql
        self.offers, self.step = self.app.offers, self.app.step

    def task(self):
        return json.loads(self.sql("SELECT data FROM task WHERE number=1")[0][0])

    def meta(self):
        return json.loads(self.sql("SELECT data FROM team")[0][0])

    def prepare(self, pipeline="docs"):
        self.click("add", "Prepare examples")
        self.app.use(1, pipeline)
        self.click("approve")

    def delivered(self, key=WORK):
        self.owner.hold.add(key)
        self.app.until(lambda _: self.sql(f"SELECT state FROM stage_run WHERE id='{key}'") == [("delivered",)])

    def abandon(self, key=WORK):
        self.delivered(key)
        self.owner.replies[key] = ABANDONED.copy()
        self.app.until(lambda r: 1 in r["held"])
        self.click("open", "1")

    def test_terminal_receipt_preserves_attempt_and_requires_fresh_authorization(self):
        self.prepare()
        self.delivered()
        self.click("open", "1")
        self.assertNotIn("reassign", self.offers())
        self.owner.unknown = WORK
        for _ in range(2):
            self.assertEqual(self.step()["pending"], [WORK])
            self.assertFalse({"assign", "retry", "reassign"} & set(self.offers()))
            self.click("reassign", "3 retry", status="refused")
        self.owner.unknown = None
        self.owner.replies[WORK] = ABANDONED.copy()
        self.assertEqual(self.step()["held"], [1])
        self.assertEqual(self.meta()["unavailable"], [2])
        self.assertEqual(self.sql("SELECT state,result FROM stage_run WHERE kind='work'"), [("refused", "abandoned")])
        self.assertEqual(self.sql("SELECT ordinal,slot,state FROM attempt"), [(1, 2, "held")])
        self.assertIn("may still be running", str(self.app.view()))
        self.assertNotIn("retry", self.offers())
        self.assertIn("assign", self.offers())
        for value in ("3", "2 retry", "1 retry", "4 retry", "03 retry", "3  retry", "3 retry now"):
            self.click("reassign", value, status="refused")
        stale = self.app.form("reassign", "3 retry")
        self.click("history")
        self.click("task")
        self.assertEqual(w.command(self.app.path, stale), {"status": "stale"})
        self.assertEqual(self.step()["status"], "blocked")
        self.assertEqual(list(self.owner.requests), ["start-2", WORK])
        event = self.click("reassign", "3 retry")
        self.assertEqual(self.sql("PRAGMA user_version"), [(101,)])
        self.assertEqual((self.task()["owner"], self.task()["ordinal"], self.task()["note"]), (3, 2, ""))
        self.assertNotIn("run", self.task())
        self.assertNotIn("reassign", self.offers())
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertEqual(w.command(self.app.path, dict(event, value="2 retry")), {"status": "refused"})
        self.assertEqual(self.app.state("done")["completed"], 1)
        self.assertEqual(self.sql("SELECT ordinal,slot,state FROM attempt ORDER BY ordinal"),
                         [(1, 2, "held"), (2, 3, "accepted")])
        self.assertEqual(self.owner.requests["work-1-2"]["session"], self.owner.handles[2])
        self.assertEqual(self.owner.requests["review-1-2"]["session"], self.owner.handles[3])
        self.assertNotIn("review-1-1", self.owner.requests)
        self.assertEqual(self.meta()["unavailable"], [2])

    def test_standby_never_acts_on_abandonment_even_after_a_lost_reply_and_migration(self):
        self.click("add", "Prepare examples")
        self.click("open", "1")
        self.click("settings")
        self.click("routing")
        self.click("standby", "3")
        self.click("home")
        self.click("approve")
        self.owner.after = WORK
        self.owner.hold.add(WORK)
        with self.assertRaises(base.LostReply):
            self.app.state("done")
        self.assertEqual(self.task()["standby"], 3)
        self.owner.unknown = WORK
        self.step()
        self.assertNotIn("start-3", self.owner.requests)
        self.owner.unknown = None
        self.owner.replies[WORK] = ABANDONED.copy()
        for old, new in ((1, 2), (2, 1)):
            w.migrate(self.app.path, {"from": old, "to": new})
            self.assertEqual(self.step()["status"], "blocked")
            self.assertEqual(list(self.owner.requests), ["start-2", WORK])
            self.assertNotIn("standby", self.task())
        self.click("open", "1")
        self.assertIn("reassign", self.offers())

    def test_abandoned_second_attempt_does_not_transfer_old_notes_or_receipts(self):
        self.owner.votes[WORK] = 2
        self.prepare()
        self.app.state("blocked")
        self.click("open", "1")
        self.assertNotIn("reassign", self.offers())
        self.click("retry", "Private correction note")
        self.click("home")
        self.abandon("work-1-2")
        self.assertIn("Private correction note", self.owner.requests["work-1-2"]["text"])
        self.click("reassign", "3 retry")
        self.app.state("done")
        wire = self.owner.requests["work-1-3"]["text"]
        self.assertIn("Work #1 A3.", wire)
        self.assertNotIn("Private correction note", wire)
        self.assertNotIn("abandoned", wire)
        self.assertEqual(self.sql("SELECT ordinal,slot FROM attempt ORDER BY ordinal"), [(1, 2), (2, 2), (3, 3)])

    def test_auto_check_cannot_move_to_the_previous_author(self):
        self.prepare("code")
        self.abandon()
        self.assertNotIn("reassign", self.offers())
        self.click("reassign", "3 retry", status="refused")
        self.click("assign", "3", status="refused")
        self.click("settings")
        self.click("routes", "4 2 1", status="refused")
        self.click("routes", "4 4 1")
        self.click("task")
        self.click("reassign", "3 retry")
        self.app.state("done")
        self.assertEqual(self.sql("SELECT kind,slot FROM stage_run WHERE ordinal=2 AND kind!='start' ORDER BY rowid"),
                         [("work", 3), ("review", 4), ("test", 4), ("lead", 1)])

    def test_no_escalation_or_later_sends_to_the_abandoned_slot(self):
        self.click("add", "Prepare examples")
        self.click("open", "1")
        self.click("settings")
        self.click("rounds", "1 lead")
        self.click("home")
        self.click("add", "Separate job")
        self.click("open", "2")
        self.click("assign", "2")
        self.click("home")
        self.click("approve")
        self.abandon()
        self.assertEqual(self.step()["held"], [1, 2])
        self.assertNotIn("inbox", self.meta())
        self.assertEqual(list(self.owner.requests), ["start-2", WORK])
        self.click("reassign", "3 retry")
        self.app.until(lambda r: r["completed"] == 1)
        self.assertNotIn("work-2-1", self.owner.requests)
        self.assertEqual(self.step()["held"], [2])

    def test_role_restrictions_and_bounded_offer_on_large_roster(self):
        module = test_roster.provider(16)
        with patch.object(base, "w", module):
            self.owner.targets = [base.token() for _ in module.SLOTS]
            self.owner.handles = [base.token() for _ in module.SLOTS]
            self.click("designer")
            self.click("members")
            self.click("pool", "writers " + ",".join(map(str, range(2, 15))))
            self.click("default-role", "writers")
            self.click("home")
            self.prepare()
            self.abandon()
            self.click("reassign", "15 retry", status="refused")
            self.click("reassign", "14 retry")
            self.assertEqual(self.task()["work_role"], "writers")
            self.app.state("done")
            self.assertEqual(self.owner.requests["work-1-2"]["session"], self.owner.handles[13])

    def test_output_lock_survives_abandonment_and_pause_until_the_new_attempt_passes(self):
        for n, text in enumerate(("Prepare examples", "Follow up"), 1):
            self.click("add", text)
            self.click("open", str(n))
            self.click("settings")
            self.click("output", "paths src/parser.rs")
            self.click("home")
        self.click("approve")
        self.delivered()
        self.click("pause")
        self.owner.replies[WORK] = ABANDONED.copy()
        self.assertEqual(self.step()["status"], "paused")
        self.click("open", "1")
        self.click("reassign", "3 retry")
        self.assertEqual(self.step()["status"], "paused")
        self.assertNotIn("start-3", self.owner.requests)
        self.click("home")
        self.assertIn("Output held by #1", str(self.app.view()))
        self.click("resume")
        self.app.state("done")
        order = list(self.owner.requests)
        self.assertLess(order.index("review-1-2"), order.index("work-2-1"))

    def test_busy_or_unconfirmed_replacement_and_live_gate_prevent_shortcut(self):
        self.click("add", "Primary")
        self.click("add", "Other")
        self.app.use(2, "solo")
        self.click("approve")
        self.owner.hold.add("work-2-1")
        self.delivered()
        self.app.until(lambda r: "work-2-1" in r["pending"])
        self.owner.replies[WORK] = ABANDONED.copy()
        self.owner.unknown = "work-2-1"
        self.app.until(lambda r: 1 in r["held"])
        self.click("open", "1")
        self.assertNotIn("reassign", self.offers())
        self.owner.unknown = None
        self.step()
        self.assertNotIn("reassign", self.offers())
        self.owner.replies["work-2-1"]["result"] = 1
        self.app.state("waiting")
        self.assertNotIn("reassign", self.offers())
        self.click("home")
        self.click("workflow")
        self.click("waiting")
        self.click("accept")
        self.click("open", "1")
        self.assertIn("reassign", self.offers())

    def test_baseline_requires_separate_assignment_and_new_file_review(self):
        self.prepare("release")
        value = f"baseline 1 1 {'a'*64} out.rs old.rs"
        self.assertEqual(w.notify(self.app.path, dict(request=base.token(), value=value)), {"status": "applied"})
        self.abandon()
        self.assertNotIn("reassign", self.offers())
        self.click("assign", "3")
        self.click("retry", "Review the files")
        self.assertTrue(self.task()["renew_baseline"])
        self.assertEqual(self.step()["status"], "blocked")
        self.assertNotIn("start-3", self.owner.requests)

    def test_resumed_work_starts_an_independent_attempt_without_the_wait(self):
        self.prepare()
        self.click("open", "1")
        self.click("defer", "external Private condition")
        self.owner.votes[WORK] = 6
        self.app.state("parked")
        self.click("unpark")
        self.click("home")
        self.abandon(WORK + "-resume")
        self.click("reassign", "3 retry")
        self.app.state("done")
        text = self.owner.requests["work-1-2"]["text"]
        self.assertNotIn("Private condition", text)
        self.assertNotIn("Resume.", text)
        self.assertNotIn("continuation", self.task())
        self.assertEqual(self.sql("SELECT id,state FROM stage_run WHERE kind='work' ORDER BY rowid"),
                         [(WORK, "parked"), (WORK + "-resume", "refused"), ("work-1-2", "passed")])

    def test_other_refusal_cannot_authorize_the_abandonment_shortcut(self):
        self.prepare()
        self.delivered()
        self.owner.replies[WORK] = dict(status="refused", reason="session")
        self.app.state("blocked")
        self.click("open", "1")
        self.assertNotIn("reassign", self.offers())
        self.click("reassign", "3 retry", status="refused")
        self.click("assign", "3")
        self.click("retry", "Inspect examples")
        self.app.state("done")

    def test_single_session_self_check_requires_separate_assignment(self):
        self.prepare("solo")
        self.abandon()
        self.assertNotIn("reassign", self.offers())
        self.assertIn("assign", self.offers())

    def test_subteam_keeps_its_own_role_repair_controls(self):
        module = test_roster.provider(5)
        with patch.object(base, "w", module):
            self.owner.targets = [base.token() for _ in module.SLOTS]
            self.owner.handles = [base.token() for _ in module.SLOTS]
            self.click("add", "Prepare examples")
            self.app.use(1, "check")
            self.click("add", "[1] Summarize")
            self.click("open", "2")
            self.click("settings")
            self.click("routing")
            self.click("subteam")
            self.click("delegate", "1")
            self.click("home")
            self.click("approve")
            self.abandon()
            self.assertNotIn("reassign", self.offers())
            self.click("assign", "4")
            self.click("retry", "Inspect examples")
            self.app.state("done")
            self.assertEqual(self.owner.requests["lead-1-2"]["session"], self.owner.handles[2])

    def test_ten_attempts_are_final(self):
        self.prepare("none")
        for attempt in range(1, 10):
            self.owner.votes[f"work-1-{attempt}"] = 2
            self.app.state("blocked")
            self.click("open", "1")
            self.click("retry", "Try again")
            self.click("home")
        self.abandon("work-1-10")
        self.assertFalse({"retry", "reassign"} & set(self.offers()))
        self.assertEqual(self.sql("SELECT count(*) FROM attempt"), [(10,)])

    def test_no_shortcut_when_next_pass_exceeds_capacity(self):
        with patch.object(w, "EFFECTS", 4):
            self.prepare()
            self.abandon()
            self.assertNotIn("reassign", self.offers())
            self.click("reassign", "3 retry", status="refused")
            self.assertEqual(self.step()["effects"], 2)


if __name__ == "__main__":
    unittest.main()
