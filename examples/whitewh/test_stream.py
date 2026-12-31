"""WhiteWh Free mode and first-assignment policy with a private scripted port."""

from contextlib import closing
import json
import sqlite3
import unittest

import test_whitewh as base
import whitewh as w


class Stream(unittest.TestCase):
    def setUp(self):
        # Reuse the contract harness without registering its tests a second time.
        self.team = base.WhiteWh()
        self.team.setUp()
        self.addCleanup(self.team.doCleanups)
        self.owner = self.team.owner
        self.click = self.team.click
        self.offers = self.team.offers
        self.sql = self.team.sql

    def task(self, n):
        return json.loads(self.sql(f"SELECT data FROM task WHERE number={n}")[0][0])

    def free(self, balance=False):
        self.click("phases")
        self.click("mode")
        if balance:
            self.click("balance")
        self.assertNotIn("extend", self.offers())
        self.click("home")
        self.click("approve")

    def close(self):
        self.click("phases")
        self.assertNotIn("mode", self.offers())
        self.assertNotIn("balance", self.offers())
        self.click("close")
        self.assertNotIn("append", self.offers())

    def warm(self):
        self.owner.hold.add("work-1-1")
        self.click("add", "Slow first job")
        self.click("add", "Quick second job")
        self.team.use(1, "none")
        self.team.use(2, "none")

    def allow_balance(self):
        self.click("phases")
        self.click("balance")
        self.click("home")
        self.click("approve")

    def test_explicit_intake_stale_offers_restart_and_drain(self):
        self.assertNotIn("approve", self.offers())
        self.click("append", "Through the wrong screen", status="refused")
        self.free()
        ready = self.team.step()
        self.assertEqual((ready["status"], ready["idle"]), ("open", True))
        self.assertFalse(self.owner.requests)
        self.owner.hold.add("work-1-1")
        self.click("add", "No implicit approval", status="refused")
        first = self.click("append", "Handle first request")
        self.assertEqual(w.command(self.team.path, first), {"status": "applied"})
        self.assertEqual(self.task(1)["admitted"], first["revision"] + 1)
        self.team.until(lambda r: "work-1-1" in self.owner.requests)
        stale = self.team.form("append", "Unconfirmed")
        self.click("pause")
        self.assertEqual(w.command(self.team.path, stale), {"status": "stale"})
        self.click("append", "[2] Invalid", status="refused")
        self.click("append", "Handle second request")
        self.click("append", "[1,2] Combine both")
        self.assertEqual(self.task(3)["deps"], [1, 2])
        self.assertEqual(self.team.step()["status"], "paused")
        self.assertNotIn("start-3", self.owner.requests)
        for old, new in ((1, 2), (2, 1)):
            self.assertEqual(w.migrate(self.team.path, {"from": old, "to": new}), {"schema": new})
            self.assertEqual(self.team.step()["status"], "paused")
        self.click("resume")
        self.team.until(lambda r: r["completed"] == 1)
        self.assertNotIn("work-3-1", self.owner.requests)
        late = self.team.form("append", "After close")
        self.close()
        self.assertEqual(w.command(self.team.path, late), {"status": "stale"})
        self.click("append", "Also after close", status="refused")
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["completed"], 3)
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(3,)])
        self.assertEqual(self.sql("SELECT task,slot FROM attempt ORDER BY task"), [(1, 2), (2, 3), (3, 2)])

    def test_idle_intake_is_not_completion_and_gate_is_not_bypassed(self):
        self.click("add", "Inspect checklist")
        self.team.use(1, "solo")
        self.free()
        self.assertEqual(self.team.state("waiting")["gate"], "decide")
        self.click("append", "[1] Review the result")
        self.assertEqual(self.team.step()["status"], "waiting")
        self.assertNotIn("work-2-1", self.owner.requests)
        self.click("workflow")
        self.click("waiting")
        self.click("accept")
        self.click("home")
        self.assertEqual(self.team.state("open")["completed"], 2)
        self.assertTrue(self.team.step()["idle"])
        self.click("phases")
        self.assertNotIn("extend", self.offers())
        self.click("home")
        self.click("append", "[2] Follow up")
        self.assertEqual(self.team.state("open")["completed"], 3)
        self.close()
        self.assertEqual(self.team.step()["status"], "done")

    def test_one_open_phase_and_no_accidental_template_or_tab_intake(self):
        self.click("add", "Prepare note")
        self.click("designer")
        self.click("templates")
        self.click("save", "Note")
        self.click("home")
        self.free()
        self.team.state("open")
        selection = base.token()
        tab = dict(surface="tab", member=self.owner.handles[1], selection=selection)
        self.click("append", "Wrong surface", tab, status="refused")
        self.assertFalse(self.offers(tab))
        self.click("designer")
        self.click("templates")
        self.click("apply", "Note", status="refused")
        self.click("home")
        self.close()
        self.click("phases")
        self.click("extend", "Another stream")
        self.free()
        self.click("phases")
        self.click("select", "1")
        self.assertNotIn("append", self.offers())
        self.click("phases")
        self.assertNotIn("close", self.offers())
        self.click("extend", "Skip intake", status="refused")
        self.click("select", "2")
        self.close()
        self.assertEqual(self.team.step()["status"], "done")
        self.click("phases")
        self.click("extend", "Standard again")
        self.assertNotIn("approve", self.offers())

    def test_paged_intake_enforces_operation_budget_before_approval(self):
        self.click("designer")
        self.click("goal", "Triage the queue")
        self.click("home")
        self.free(balance=True)
        self.click("pause")
        for i in range(62):
            self.click("append", f"Submission {i + 1}")
        self.click("append", "Too many operations", status="refused")
        self.assertIn("Not enough operations", str(self.team.view()))
        self.click("prev")
        self.assertIn("prev", self.offers())
        self.assertIn("next", self.offers())
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(62,)])
        self.assertFalse(self.owner.requests)
        self.click("designer")
        self.click("catalog")
        self.click("default", "none")
        self.click("home")
        self.click("append", "One more operation")
        self.assertEqual(self.task(63)["pipeline"], "none")
        self.assertEqual(self.task(1)["pipeline"], "docs")
        self.assertNotIn("append", self.offers())

    def test_strict_by_default_and_no_speculative_launch(self):
        self.warm()
        self.click("add", "Wait for Worker A")
        self.click("approve")
        self.team.until(lambda r: r["completed"] == 1)
        for _ in range(3):
            self.team.step()
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertNotIn("append", self.offers())
        self.click("phases")
        self.assertNotIn("balance", self.offers())
        self.click("home")
        self.owner.replies["work-1-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.handles[1])

    def test_only_confirmed_idle_alternate_and_first_attempt_can_move(self):
        self.owner.hold.add("work-1-1")
        self.click("add", "Occupy worker A")
        self.click("add", "[1] Worker B not yet started")
        self.click("add", "Another job for A")
        self.allow_balance()
        self.team.until(lambda r: "work-1-1" in self.owner.requests)
        for _ in range(3):
            self.team.step()
        self.assertNotIn("start-3", self.owner.requests)
        self.assertNotIn("work-3-1", self.owner.requests)

    def test_balanced_stream_survives_lost_send_reply_and_keeps_correction(self):
        self.warm()
        self.free(balance=True)
        self.team.until(lambda r: r["completed"] == 1)
        self.click("append", "Ready on either worker")
        self.owner.after = "work-3-1"
        self.owner.hold.add("review-3-1")
        # A read must never move a task, even if next_job finds an alternate.
        for _ in range(3):
            self.team.view()
            self.assertEqual(self.task(3)["owner"], 2)
        with self.assertRaises(base.LostReply):
            self.team.step()
        self.assertEqual((self.task(3)["moved_from"], self.task(3)["owner"]), (2, 3))
        self.assertEqual(self.sql("SELECT slot FROM attempt WHERE task=3"), [(3,)])
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.handles[2])
        self.click("open", "3")
        self.assertIn("moved from slot 2 to slot 3", str(self.team.view()))
        self.assertNotIn("assign", self.offers())
        self.click("home")
        w.migrate(self.team.path, {"from": 1, "to": 2})
        self.team.until(lambda r: "review-3-1" in self.owner.requests)
        self.assertEqual(self.owner.requests["review-3-1"]["session"], self.owner.handles[3])
        # The original worker is free by the time the review returns. A
        # correction must wait for the worker that actually did the job.
        self.owner.hold.add("work-4-1")
        self.click("append", "Occupy worker B")
        self.team.until(lambda r: "work-4-1" in self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.owner.replies["review-3-1"]["result"] = 4
        w.migrate(self.team.path, {"from": 2, "to": 1})
        for _ in range(3):
            self.team.step()
        self.assertNotIn("work-3-2", self.owner.requests)
        self.owner.replies["work-4-1"]["result"] = 1
        self.close()
        self.assertEqual(self.team.state("done")["returns"], 1)
        self.assertEqual(self.owner.requests["work-3-2"]["session"], self.owner.handles[2])
        self.assertEqual(self.sql("SELECT slot FROM attempt WHERE task=3 ORDER BY ordinal"), [(3,), (3,)])

    def test_assigned_checked_single_session_and_locked_jobs_stay_put(self):
        self.warm()
        self.click("open", "1")
        self.click("settings")
        self.click("output", "guide")
        self.click("home")
        self.click("add", "Explicit selection")
        self.click("open", "3")
        self.click("assign", "2")
        self.click("home")
        self.click("add", "[1] Dependent")
        self.click("add", "Automatic test routes")
        self.team.use(5, "code")
        self.click("add", "[1] Dependent")
        self.click("add", "Self check")
        self.team.use(7, "solo")
        self.click("add", "[1] Dependent")
        self.click("add", "Pinned stage")
        self.click("open", "9")
        self.click("settings")
        self.click("routes", "3 0 0")
        self.click("home")
        self.click("add", "[1] Dependent")
        self.click("designer")
        self.click("session")
        self.click("slot", "2")
        self.click("step", "[2] A named session")
        self.click("home")
        self.team.use(11, "none")
        self.click("add", "[1] Dependent")
        self.click("add", "Locked output")
        self.click("open", "13")
        self.click("settings")
        self.click("output", "guide")
        self.click("home")
        self.click("add", "[1] Dependent")
        self.click("add", "Safe to move")
        self.allow_balance()
        self.team.until(lambda r: r["completed"] == 2)
        self.assertEqual(sorted(k for k in self.owner.requests if k.startswith("work-")),
                         ["work-1-1", "work-15-1", "work-2-1"])
        self.assertEqual(self.task(15)["owner"], 3)
        for number in range(3, 15, 2):
            self.assertEqual(self.task(number)["owner"], 2)

    def test_worker_b_can_yield_to_worker_a_and_person_can_reassign_a_held_job(self):
        self.click("add", "Short job")
        self.click("add", "Long job")
        self.click("add", "[2] Wait for long job")
        self.click("add", "Another job")
        self.owner.hold.add("work-2-1")
        self.owner.votes["work-4-1"] = 2
        self.allow_balance()
        self.team.until(lambda r: 4 in r["held"])
        self.assertEqual(self.owner.requests["work-4-1"]["session"], self.owner.handles[1])
        self.assertEqual((self.task(4)["moved_from"], self.task(4)["owner"]), (3, 2))
        self.click("open", "4")
        self.click("assign", "3")
        self.click("retry", "Use a clean fixture")
        self.click("home")
        self.owner.replies["work-2-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual(self.sql("SELECT slot FROM attempt WHERE task=4 ORDER BY ordinal"), [(2,), (3,)])
        self.assertEqual(self.owner.requests["work-4-2"]["session"], self.owner.handles[2])
        self.click("open", "4")
        self.assertIn("moved from slot 3 to slot 2", str(self.team.view()))

    def test_preferred_jobs_take_priority_and_uncertain_busy_worker_does_not_trigger_transfer(self):
        self.warm()
        self.click("add", "Can move")
        self.click("add", "Ready on preferred worker")
        self.team.use(4, "none")
        self.allow_balance()
        self.team.until(lambda r: "work-1-1" in self.owner.requests)
        self.owner.unknown = "work-1-1"
        self.team.until(lambda r: r["completed"] == 2)
        self.assertIn("work-4-1", self.owner.requests)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.owner.unknown = None
        self.team.until(lambda r: "work-3-1" in self.owner.requests)
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.handles[2])

    def test_lost_before_admission_never_retargets_or_replays(self):
        self.warm()
        self.free(balance=True)
        self.team.until(lambda r: r["completed"] == 1)
        self.click("append", "First send will be lost")
        self.owner.before = "work-3-1"
        with self.assertRaises(base.LostReply):
            self.team.step()
        self.owner.before = None
        self.owner.replies["work-1-1"]["result"] = 1
        for _ in range(3):
            self.assertEqual(self.team.step()["status"], "blocked")
            self.assertNotIn("work-3-1", self.owner.requests)
        self.assertNotIn("append", self.offers())
        self.click("open", "3")
        self.assertNotIn("assign", self.offers())
        self.assertNotIn("retry", self.offers())
        self.assertEqual(self.sql("SELECT slot,state FROM stage_run WHERE id='work-3-1'"), [(3, "missing")])

    def test_template_workers_and_explicit_review_routes_are_never_movable(self):
        self.warm()
        self.click("designer")
        self.click("templates")
        self.click("save", "Batch")
        self.click("apply", "Batch")
        self.click("phases")
        self.click("barrier")
        self.click("balance")
        self.click("home")
        self.click("add", "Fixed review")
        self.click("open", "5")
        self.click("settings")
        self.click("routes", "4 0 0")
        self.click("home")
        self.click("phases")
        self.click("select", "1")
        self.click("approve")
        self.team.until(lambda r: r["completed"] == 1)
        self.click("phases")
        self.click("select", "2")
        self.click("approve")
        self.team.until(lambda r: r["completed"] == 2)
        for _ in range(3):
            self.team.step()
        self.assertIn("work-4-1", self.owner.requests)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertNotIn("work-5-1", self.owner.requests)

    def test_unknown_provenance_in_old_draft_never_becomes_movable(self):
        self.warm()
        self.click("add", "Older task without an assignment marker")
        task = self.task(3)
        del task["automatic_slot"]
        with closing(sqlite3.connect(self.team.path)) as db, db:
            db.execute("UPDATE task SET data=? WHERE number=3", (json.dumps(task),))
        self.allow_balance()
        self.team.until(lambda r: r["completed"] == 1)
        self.team.step()
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertEqual(self.task(3), task)


if __name__ == "__main__":
    unittest.main()
