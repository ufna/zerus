"""An unavailable binding must not consume later assignments."""
import json
import unittest

import test_whitewh
import whitewh as w


class MemberStatus(unittest.TestCase):
    def setUp(self):
        self.app = a = test_whitewh.WhiteWh()
        a.setUp()
        self.addCleanup(a.doCleanups)
        self.click = a.click

    def queue(self, count=6, *, pipeline="none", slot=2):
        a = self.app
        for n in range(1, count+1):
            self.click("add", "Short trial " + str(n))
            self.click("open", str(n))
            self.click("assign", str(slot))
            self.click("pipeline", pipeline)
            self.click("home")

    def labels(self):
        return w.groups(self.app.path, {"features": ["notices/1"]})["notices"]

    def test_only_recent_delivered_member_activity_counts_and_never_resolves_a_task(self):
        a = self.app
        self.queue(2)
        self.click("approve")
        key = "work-1-1"
        a.owner.hold.add(key)
        a.until(lambda r: key in a.owner.replies)
        for i, (state, age, message) in enumerate([
                ("needs_attention", 0, "Needs attention"), ("working", 80, None),
                ("exited", 0, "Session exited"), ("idle", 8, None),
                ("idle", 160, "Idle without result"), ("invalid", 50, None),
                ("unreadable", 140, "Status unavailable")]):
            with self.subTest(state=state, age=age):
                at = w.now() - 9 + i
                a.owner.replies[key]["activity"] = dict(state=state, since=at-age, sampled=at)
                self.assertEqual(a.step()["pending"], [key])
                labels = self.labels()
                if message:
                    self.assertTrue(any(message in label for label in labels), labels)
                elif state != "invalid":
                    self.assertEqual(labels, [])
                self.assertNotIn("work-2-1", a.owner.requests)
        a.owner.replies[key] = {"status": "confirmed", "result": 1}
        a.step()
        self.assertFalse(self.labels())
        self.assertEqual(len([v for v in a.owner.requests if v == key]), 1)

    def test_six_stale_offers_spend_one_send_and_wait_for_operator(self):
        a = self.app
        self.queue()
        self.click("approve")
        for i in range(1, 7):
            a.owner.reject[f"work-{i}-1"] = "stale"
        r = a.state("blocked")
        self.assertEqual(list(a.owner.requests), ["start-2", "work-1-1"])
        self.assertEqual((r["effects"], r["held"]), (2, [1]))
        self.assertEqual(sum("Member check needed" in x for x in self.labels()), 1)
        for _ in range(4):
            self.assertEqual(a.step(), r)
        a.owner.reject.clear()
        self.click("designer")
        self.click("members")
        self.click("resume-slot", "3", status="refused")
        self.click("resume-slot", "2")
        self.assertNotIn("resume-slot", a.offers())
        final = a.state("blocked")
        self.assertEqual((final["completed"], final["held"], final["effects"]), (5, [1], 7))
        self.assertEqual(a.sql("SELECT state FROM stage_run WHERE id='work-1-1'"), [("refused",)])
        self.assertFalse(any("Member check needed" in x for x in self.labels()))

    def test_other_members_keep_running_while_stale_assignment_can_be_changed(self):
        a = self.app
        self.queue(3)
        self.click("open", "3")
        self.click("assign", "3")
        self.click("home")
        self.click("approve")
        a.owner.reject["work-1-1"] = "stale"
        r = a.state("blocked")
        self.assertEqual((r["completed"], r["held"]), (1, [1]))
        self.click("open", "2")
        self.click("assign", "3")
        self.assertEqual(a.state("blocked")["completed"], 2)
        self.assertEqual(a.owner.requests["work-2-1"]["session"], a.owner.handles[2])

    def test_changed_reviewer_does_not_consume_the_next_work_request(self):
        a = self.app
        self.queue(2, pipeline="docs")
        self.click("approve")
        a.owner.reject["review-1-1"] = "stale"
        a.state("blocked")
        self.assertNotIn("review-2-1", a.owner.requests)
        task = json.loads(a.sql("SELECT data FROM task WHERE number=2")[0][0])
        self.assertEqual(task["state"], "queued")
        self.assertEqual(a.sql("PRAGMA user_version"), [(2201,)])

    def test_unknown_does_not_authorize_member_resume(self):
        a = self.app
        self.queue(2)
        self.click("approve")
        a.until(lambda r: r["pending"] == ["work-1-1"])
        a.owner.unknown = "work-1-1"
        a.step()
        self.click("designer")
        self.click("members")
        self.assertNotIn("resume-slot", a.offers())
        self.assertEqual(list(a.owner.requests), ["start-2", "work-1-1"])
