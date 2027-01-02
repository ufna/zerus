"""WhiteWh Free mode and first-assignment policy with a private scripted port."""

from contextlib import closing
import json
import sqlite3
import unittest
from unittest.mock import patch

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

    def automatic(self, phase="1", draft=True):
        self.click("phases")
        if draft:
            self.click("mode")
        self.click("auto", phase)
        self.assertIn("manual", self.offers())
        self.click("home")
        self.assertIn("Auto-accept ON", str(self.team.view()))

    def propose(self, title):
        self.click("workflow")
        self.click("operations")
        self.click("inbox")
        self.click("propose", title)

    def test_desktop_free_intake_cannot_admit_operator_gates_or_accept_a_pending_one(self):
        self.free()
        self.click("designer")
        self.click("catalog")
        self.click("default", "release")
        self.click("home")

        def blocked(action, value):
            self.assertIn(action, self.offers(base.SOURCE_PAGE))
            self.assertNotIn(action, self.offers(base.PAGE))
            self.click(action, value, location=base.PAGE, status="refused")

        blocked("append", "Package the release")
        self.click("phases")
        blocked("urgent-phase", "Emergency patch")
        blocked("auto", "1")
        self.click("home")
        self.click("workflow")
        self.click("operations")
        blocked("urgent", "Emergency patch")
        self.click("inbox")
        blocked("propose", "Package the release")
        self.assertFalse(self.owner.requests)
        self.click("propose", "Package the release")
        self.team.state("open")
        blocked("allow", None)
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])
        self.click("deny", "Manual review instead", base.PAGE)
        self.click("home", location=base.PAGE)
        self.click("designer", location=base.PAGE)
        self.click("catalog", location=base.PAGE)
        self.click("default", "docs", base.PAGE)
        self.click("home", location=base.PAGE)
        self.click("append", "Check the release notes", base.PAGE)
        self.assertEqual(self.team.state("open")["completed"], 1)

    def test_desktop_cannot_use_an_operator_only_auto_approval(self):
        self.click("designer")
        self.click("catalog")
        self.click("default", "release")
        self.click("home")
        self.automatic()
        self.click("auto-add", "Prepare release", base.PAGE, status="refused")
        self.click("workflow")
        self.click("operations")
        self.click("auto-urgent", "Urgent release", base.PAGE, status="refused")
        self.click("inbox")
        self.click("propose", "Ask about releasing", base.PAGE, status="refused")
        self.assertEqual(self.team.step()["total"], 0)
        self.assertFalse(self.owner.requests)
        self.click("home")
        self.click("auto-add", "Prepare release")
        self.assertEqual(self.team.state("build")["build_task"], 1)

    def test_owner_urgent_release_is_separate_and_first_with_unchanged_normal_tasks(self):
        self.click("add", "Prepare release notes")
        self.click("add", "Prepare screenshots")
        self.click("phases")
        self.click("urgent-phase", "Would bypass draft approval", status="refused")
        self.click("home")
        self.click("approve")
        normal = [self.task(1), self.task(2)]
        self.click("phases")
        stale = self.team.form("urgent-phase", "Obsolete task")
        self.click("pause")
        self.assertEqual(w.command(self.team.path, stale), {"status": "stale"})
        self.assertNotIn("urgent-phase", self.offers())
        self.click("resume")
        self.click("urgent-phase", "[9] Unknown dependency", status="refused")
        event = self.click("urgent-phase", "Check service status")
        self.assertEqual(w.command(self.team.path, event), {"status": "applied"})
        self.assertEqual([self.task(1), self.task(2)], normal)
        self.assertEqual(self.task(3)["phase"], 2)
        self.assertTrue(self.task(3)["urgent"])
        self.assertNotIn("append", self.offers())
        self.click("workflow")
        self.click("operations")
        self.click("priority", "3 normal", status="refused")
        self.click("home")
        self.assertEqual(self.team.state("done")["completed"], 3)
        work = [k for k in self.owner.requests if k.startswith("work-")]
        self.assertEqual(work[0], "work-3-1")
        self.assertIn("review-3-1", self.owner.requests)
        self.assertEqual(self.sql("SELECT task,slot FROM attempt ORDER BY task"), [(1, 2), (2, 3), (3, 2)])
        self.click("phases")
        self.assertNotIn("urgent-phase", self.offers())
        self.click("select", "1")
        self.click("phases")
        self.assertNotIn("urgent-phase", self.offers())

    def test_parallel_urgent_phase_preserves_normal_reservation_recovery_and_next_barrier(self):
        self.free(balance=True)
        self.owner.hold.add("work-1-1")
        self.click("append", "Route a pending issue")
        self.team.until(lambda status: "work-1-1" in status["pending"])
        pending = self.task(1)
        request = self.owner.requests["work-1-1"]
        self.click("phases")
        self.click("urgent-phase", "Handle the interruption")
        self.assertEqual(self.task(1), pending)
        with w.store(self.team.path) as db:
            p = w.Project(db)
            self.assertTrue(p.phase()["balance"] and not p.phase()["barrier"])
            self.assertTrue(p.intake() and not p.intake(selected=True))
        self.owner.after = "work-2-1"
        with self.assertRaises(base.LostReply):
            self.team.until(lambda status: status["completed"])
        self.click("phases")
        self.assertNotIn("close", self.offers())
        self.click("select", "1")
        self.close()
        self.click("phases")
        self.click("extend", "After the queue")
        self.click("add", "Wait for the earlier tasks")
        self.click("approve")
        self.team.until(lambda status: status["completed"] == 1)
        self.assertEqual(self.task(2)["state"], "accepted")
        self.assertEqual(self.task(3)["phase"], 3)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertEqual(self.owner.requests["work-1-1"], request)
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["completed"], 3)
        self.assertEqual(self.sql("SELECT task,ordinal FROM attempt ORDER BY task"), [(1, 1), (2, 1), (3, 1)])

    def test_only_urgent_release_skips_barrier_and_free_policy_survives_until_migration(self):
        self.click("add", "First phase remains a draft")
        self.click("phases")
        self.click("extend", "Blocked queue")
        self.automatic("2")
        self.click("auto-add", "Obey the earlier barrier")
        self.click("phases")
        self.click("urgent-phase", "Run on the free worker")
        self.team.until(lambda result: result["completed"] == 1)
        self.assertEqual([self.task(i)["state"] for i in (1, 2, 3)], ["queued", "queued", "accepted"])
        self.assertNotIn("work-2-1", self.owner.requests)
        self.click("phases")
        self.assertNotIn("extend", self.offers())
        self.assertNotIn("auto", self.offers())
        self.click("select", "2")
        self.assertIn("Auto-accept ON", str(self.team.view()))
        self.propose("[2] Earlier dependencies still apply")
        self.team.state("open")
        self.assertEqual((self.task(4)["phase"], self.task(4)["deps"]), (2, [2]))
        self.assertEqual(self.task(4)["auto"], self.task(2)["auto"])
        self.click("home")
        for old, new in ((1, 2), (2, 1)):
            self.assertEqual(w.migrate(self.team.path, {"from": old, "to": new}), {"schema": new})
            self.assertEqual(self.sql("PRAGMA user_version"), [(300 + new,)])
            self.assertIn("Auto-accept off", str(self.team.view()))
        self.close()
        self.click("phases")
        self.click("select", "1")
        self.assertFalse(self.owner.requests.get("work-1-1"))
        self.click("approve")
        self.assertEqual(self.team.state("done")["completed"], 4)

    def test_urgent_phase_cannot_skip_a_gate_or_a_requested_dependency(self):
        self.click("add", "Check with the owner")
        self.team.use(1, "solo")
        self.click("approve")
        self.assertEqual(self.team.state("waiting")["gate"], "decide")
        self.click("phases")
        self.click("urgent-phase", "[1] Review the decision")
        self.assertEqual(self.task(2)["deps"], [1])
        self.assertEqual(self.team.step()["status"], "waiting")
        self.assertNotIn("work-2-1", self.owner.requests)
        self.click("workflow")
        self.click("waiting")
        self.click("accept")
        self.assertEqual(self.team.state("done")["completed"], 2)

    def test_designer_projects_separate_phases_and_preserves_open_queue_selection(self):
        from test_designer import Fixture
        self.free()
        self.click("append", "Original")
        self.click("phases")
        self.click("urgent-phase", "Review outage")
        self.click("phases")
        self.click("select", "1")
        self.click("append", "[1] Continue original")
        snapshot = Fixture(self.team.path).export()
        self.assertEqual([t["phase"] for t in snapshot["tasks"]], [1, 2, 1])
        self.assertEqual([p["barrier"] for p in snapshot["phases"]], [True, False])
        self.assertIn("Urgent", snapshot["phases"][1]["name"])
        self.assertEqual(snapshot["tasks"][2]["deps"], [1])
        self.assertIn("append", self.offers())
        self.assertFalse(self.owner.requests)

    def test_longest_balanced_roster_offer_fits_and_runs_the_reviewed_pipeline(self):
        from test_roster import Roster
        roster = Roster()
        self.addCleanup(roster.doCleanups)
        roster.install(16)
        name = "abcdefghijklmnop"
        for key, value in (("designer", None), ("catalog", None), ("builder", None),
                           ("append-review", None), ("save", name), ("default", name), ("home", None),
                           ("phases", None), ("mode", None), ("balance", None), ("home", None),
                           ("approve", None), ("phases", None)):
            roster.click(key, value)
        offer, = [a for a in roster.view()["actions"] if a["id"] == "urgent-phase"]
        self.assertIn(name, offer["label"])
        self.assertTrue(offer["label"].endswith(", 15"))
        roster.click("urgent-phase", "Inspect failure")
        self.assertEqual(roster.task(1)["pipeline"], name)
        self.assertEqual(roster.team.state("open")["completed"], 1)
        self.assertEqual(roster.sql("SELECT slot FROM stage_run WHERE kind='review'"), [(16,)])

    def test_auto_accept_never_sweeps_existing_drafts_or_upgrades_draft_only_edits(self):
        self.click("phases")
        self.assertNotIn("auto", self.offers())
        self.click("mode")
        self.click("auto", "2", status="refused")
        self.click("home")
        self.assertIn("Auto-accept off", str(self.team.view()))
        self.click("add", "Unapproved draft")
        self.click("phases")
        self.click("auto", "1", status="refused")
        self.click("extend", "Skip the closed gate", status="refused")
        self.assertTrue(self.team.step()["idle"])
        self.assertFalse(self.owner.requests)
        self.click("home")
        self.click("open", "1")
        self.click("settings")
        self.click("remove", "1")
        self.automatic(draft=False)
        self.click("add", "Offline Designer draft", status="refused")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])
        self.click("designer")
        self.click("session")
        self.click("step", "Explicit step still needs approval")
        self.click("home")
        self.assertIn("Auto-accept off", str(self.team.view()))
        self.assertTrue(self.team.step()["idle"])
        self.assertFalse(self.owner.requests)

    def test_auto_first_addition_opens_only_the_free_phase_and_keeps_barrier(self):
        self.click("add", "Unapproved earlier phase")
        self.click("phases")
        self.click("extend", "Open queue")
        self.automatic("2")
        self.click("auto-add", "[2] Invalid", status="refused")
        self.assertTrue(self.team.step()["idle"])
        event = self.click("auto-add", "[1] Review the earlier work")
        self.assertEqual(self.task(2)["admitted"], event["revision"] + 1)
        self.assertNotIn("admitted", self.task(1))
        self.assertIn("append", self.offers())
        self.assertTrue(self.team.step()["idle"])
        self.assertFalse(self.owner.requests)
        self.click("phases")
        self.click("select", "1")
        self.assertIn("approve", self.offers())
        self.click("approve")
        self.assertEqual(self.team.state("open")["completed"], 2)
        self.assertEqual(self.sql("PRAGMA user_version"), [(201,)])
        self.click("phases")
        self.click("select", "2")
        self.assertIn("Auto-accept ON", str(self.team.view()))
        for old, new in ((1, 2), (2, 1)):
            w.migrate(self.team.path, {"from": old, "to": new})
            self.assertEqual(self.sql("PRAGMA user_version"), [(200 + new,)])
            self.assertIn("Auto-accept off", str(self.team.view()))
        self.click("open", "2")
        self.assertIn("Auto-accepted", str(self.team.view()))
        self.click("home")
        self.close()
        self.assertEqual(self.team.step()["status"], "done")

    def test_new_lead_addition_auto_accepts_once_and_obeys_the_pipeline(self):
        self.automatic()
        self.owner.votes["consult-0-1"] = 2
        self.owner.after = "consult-0-1"
        self.propose("Restore a missing section")
        self.assertIn("Auto-accept ON", str(self.team.view()))
        with self.assertRaises(base.LostReply):
            self.team.state("open")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])
        result = self.team.state("open")
        self.assertEqual((result["completed"], result["effects"]), (1, 6))
        self.assertIn("review-1-1", self.owner.requests)
        self.assertTrue(self.task(1)["urgent"])
        self.assertIn("Auto-accepted", str(self.team.view()))
        self.assertNotIn("allow", self.offers())
        self.click("home")
        self.propose("[1] Check links")
        self.assertEqual(self.team.state("open")["completed"], 2)
        self.assertEqual(self.task(2)["deps"], [1])
        self.assertEqual(self.sql("SELECT count(*) FROM attempt"), [(2,)])

    def test_lead_ideas_from_before_opt_in_or_an_earlier_opt_in_stay_manual(self):
        self.free()
        self.owner.hold.add("consult-0-1")
        self.propose("Previous request")
        self.team.until(lambda r: "consult-0-1" in r["pending"])
        self.click("home")
        self.automatic(draft=False)
        self.owner.replies["consult-0-1"]["result"] = 1
        self.team.state("open")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])
        self.owner.hold.add("consult-0-2")
        self.propose("Previous activation")
        self.team.until(lambda r: "consult-0-2" in r["pending"])
        self.click("home")
        self.click("phases")
        self.click("manual")
        self.click("auto", "1")
        self.click("home")
        self.owner.replies["consult-0-2"]["result"] = 2
        self.team.state("open")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(0,)])
        self.click("workflow")
        self.click("waiting")
        self.click("inbox")
        for number in ("1", "2"):
            self.click("letter", number)
            self.assertIn("allow", self.offers())
            self.click("inbox")

    def test_pause_or_settings_changes_retire_standing_approval(self):
        self.free()
        self.automatic(draft=False)
        self.click("pause")
        self.click("resume")
        self.assertIn("Auto-accept off", str(self.team.view()))
        self.automatic(draft=False)
        self.owner.hold.add("consult-0-1")
        self.propose("Preserve approved checks")
        self.team.until(lambda r: "consult-0-1" in r["pending"])
        self.click("home")
        self.click("designer")
        self.click("catalog")
        self.click("default", "none")
        self.click("default", "docs")
        self.click("home")
        self.assertIn("Auto-accept off", str(self.team.view()))
        self.owner.replies["consult-0-1"]["result"] = 1
        self.team.state("open")
        self.assertFalse(self.sql("SELECT * FROM task"))

    def test_owner_can_pause_empty_draft_before_pending_lead_decision(self):
        self.automatic()
        self.owner.hold.add("consult-0-1")
        self.propose("Await a decision")
        self.team.until(lambda r: "consult-0-1" in r["pending"])
        self.click("home")
        self.click("phases")
        self.click("pause")
        self.owner.replies["consult-0-1"]["result"] = 1
        self.team.step()
        self.click("resume")
        self.assertIn("auto", self.offers())
        self.click("home")
        self.assertIn("Auto-accept off", str(self.team.view()))
        self.assertTrue(self.team.step()["idle"])
        self.assertFalse(self.sql("SELECT * FROM task"))

    def test_auto_accept_only_for_additions_and_no_late_sweep_after_stale_or_invalid_result(self):
        self.click("add", "Older draft")
        self.click("phases")
        self.click("extend", "Stream")
        self.automatic("2")
        self.click("approve")
        self.owner.votes["consult-0-1"] = 3
        self.propose("Invalid numeric choice")
        self.team.state("open")
        self.click("inbox")
        self.click("assess", "1")
        self.team.state("open")
        self.assertIn("allow", self.offers())
        self.assertEqual(self.task(1)["pipeline"], "docs")
        self.click("home")
        self.propose("Stale after another owner addition")
        self.click("home")
        self.click("append", "Original request number taken")
        self.team.state("open")
        self.assertEqual(self.sql("SELECT count(*) FROM task"), [(2,)])
        self.assertNotIn("work-2-1", self.owner.requests)

    def test_auto_accept_counts_every_start_and_send_including_the_consultation(self):
        with patch.object(w, "EFFECTS", 5):
            self.automatic()
            self.click("workflow")
            self.click("operations")
            self.click("inbox")
            self.click("propose", "Needs six effects", status="refused")
            self.assertFalse(self.owner.requests)
        with patch.object(w, "EFFECTS", 6):
            self.click("propose", "Exactly six effects")
            self.assertEqual(self.team.state("open")["effects"], 6)
            self.click("home")
            self.assertNotIn("append", self.offers())

    def test_auto_accept_rechecks_remaining_budget_at_receipt(self):
        self.free()
        self.automatic(draft=False)
        self.owner.hold.add("consult-0-1")
        self.propose("New work")
        self.team.until(lambda r: "consult-0-1" in r["pending"])
        self.owner.replies["consult-0-1"]["result"] = 1
        with patch.object(w, "EFFECTS", 5):
            self.team.state("open")
        for _ in range(3):
            self.team.step()
        self.assertFalse(self.sql("SELECT * FROM task"))
        self.assertIn("allow", self.offers())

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

    def exchange(self):
        self.warm()
        self.click("add", "Work with a separate tester")
        self.team.use(3, "code")
        self.click("phases")
        self.click("balance")
        self.click("home")
        self.click("open", "3")
        self.click("preview")
        self.click("swap-test")
        self.assertIn("fixed-test", self.offers())

    def test_reviewed_exchange_commits_both_slots_once_even_after_lost_reply(self):
        self.exchange()
        self.click("task")
        self.click("home")
        self.click("approve")
        self.owner.after = "work-3-1"
        with self.assertRaises(base.LostReply):
            self.team.until(lambda _: "work-3-1" in self.owner.requests)
        task = self.task(3)
        self.assertEqual((task["owner"], task["moved_from"], task["routes"]), (3, 2, [0, 2, 0]))
        self.assertNotIn("swap_test", task)
        self.team.until(lambda _: "review-3-1" in self.owner.requests)
        self.team.step()
        self.assertNotIn("test-3-1", self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.team.state("done")["completed"], 3)
        for stage, slot in (("work", 3), ("review", 4), ("test", 2), ("lead", 1)):
            self.assertEqual(self.owner.requests[f"{stage}-3-1"]["session"], self.owner.handles[slot - 1])

    def test_explicit_checks_retire_an_exchange_and_never_reenable_it(self):
        self.exchange()
        self.click("task")
        self.click("settings")
        self.click("routes", "4 3 1")
        self.assertNotIn("swap_test", self.task(3))
        self.click("task")
        self.click("preview")
        self.assertNotIn("swap-test", self.offers())

    def test_checked_member_can_resume_the_reviewed_exchange_without_retrying_refused_work(self):
        self.exchange()
        self.click("task")
        self.click("home")
        # The tester must first have returned a valid result on this binding.
        self.click("add", "Another job for the tester")
        self.team.use(4, "none")
        self.owner.reject["work-4-1"] = "stale"
        self.click("approve")
        self.team.until(lambda _: self.task(4)["state"] == "held")
        self.assertEqual(self.task(3)["swap_test"], [2, 3])
        for _ in range(3):
            self.team.step()
        self.assertNotIn("work-3-1", self.owner.requests)
        self.click("designer")
        self.click("members")
        self.click("resume-slot", "3")
        self.team.until(lambda _: "work-3-1" in self.owner.requests)
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.handles[2])
        self.assertEqual(self.task(3)["routes"], [0, 2, 0])
        self.assertNotIn("swap_test", self.task(3))
        self.assertEqual(self.task(4)["state"], "held")
        self.assertNotIn("work-4-2", self.owner.requests)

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
