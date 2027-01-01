"""Exercise the guest's single gate across independent released phases."""

import json
import subprocess
import sys
import unittest
from unittest.mock import patch

import test_whitewh as base
import whitewh as w


class ParallelGates(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()
        self.click = self.app.click
        self.owner = self.app.owner

    def task(self, number):
        return json.loads(self.app.sql(f"SELECT data FROM task WHERE number={number}")[0][0])

    def pin(self, report, number=1, kind="build"):
        self.ticket = report["ticket"]
        self.subject = self.task(number)
        self.original = dict(id=f"{kind}-{number}-1", kind=kind, task=number, ordinal=1, ticket=self.ticket)
        self.idle_status = "build" if kind == "build" else "waiting"
        self.assert_gate(report)

    def assert_gate(self, report):
        n = self.original["task"]
        self.assertEqual((report["gate"], report["build_task"], report["build_attempt"], report["ticket"]),
                         (self.original["kind"], n, 1, self.ticket))
        meta = json.loads(self.app.sql("SELECT data FROM team")[0][0])
        self.assertEqual(meta["gate"], self.original)
        self.assertEqual(self.task(n), self.subject)
        self.assertEqual(self.app.sql("SELECT id,task,ordinal,ticket FROM stage_run WHERE state='gate'"),
                         [(self.original["id"], n, 1, self.ticket)])

    def step(self):
        report = self.app.step()
        self.assert_gate(report)
        return report

    def drain_parallel(self, completed):
        for _ in range(16):
            report = self.step()
            if report["idle"]:
                break
            self.assertEqual(report["status"], "active")
        self.assertEqual((report["status"], report["idle"], report["completed"], report["pending"]),
                         (self.idle_status, True, completed, []))

    def assert_waiting(self, *numbers):
        for _ in range(2):
            report = self.step()
            self.assertEqual((report["status"], report["idle"]), (self.idle_status, True))
            self.assertFalse(self.owner.calls)
        for number in numbers:
            self.assertEqual(self.task(number)["state"], "queued")
            self.assertNotIn(f"work-{number}-1", self.owner.requests)

    def parallel(self, name="Documentation"):
        self.click("phases")
        self.click("extend", name)
        self.click("phases")
        self.click("barrier")
        self.click("home")

    def output(self, number, path):
        self.click("open", str(number))
        self.click("settings")
        self.click("output", "paths " + path)
        self.click("home")

    def release(self):
        self.click("add", "Prepare package")
        self.app.use(1, "release")
        self.click("approve")

    def attest(self, ticket, status="applied"):
        event = dict(request=base.token(), value=f"{ticket} pass " + "a" * 64)
        self.assertEqual(w.notify(self.app.path, event), {"status": status})

    def start_sibling(self, pipeline="docs"):
        self.parallel()
        self.click("add", "Write notes")
        if pipeline != "docs":
            self.app.use(2, pipeline)
        self.click("approve")

    def alongside_waiting_gate(self, pipeline, kind):
        self.click("add", "Prepare package")
        self.app.use(1, pipeline)
        self.click("approve")
        self.pin(self.app.state("waiting"), kind=kind)
        self.owner.hold.add("work-2-1")
        self.start_sibling()
        self.assert_gate(self.app.until(lambda r: "work-2-1" in r["pending"], limit=3))
        report = self.step()
        self.assertEqual((report["status"], report["idle"], report["pending"]),
                         ("active", False, ["work-2-1"]))
        self.owner.replies["work-2-1"]["result"] = 1
        self.drain_parallel(1)
        self.assertIn("review-2-1", self.owner.requests)
        self.assertEqual(self.task(2)["state"], "accepted")

    def test_command_receipt_still_belongs_to_the_original_task(self):
        self.click("designer")
        self.click("catalog")
        self.click("builder")
        self.click("append-gate", "command")
        self.click("save", "check-script")
        self.click("home")
        self.alongside_waiting_gate("check-script", "command")
        self.attest(self.ticket, "stale")
        event = dict(request=base.token(), value=f"command {self.ticket} accepted " + "b" * 64)
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_owner_gate_keeps_its_manual_build_review(self):
        self.alongside_waiting_gate("desktop", "owner")
        self.attest(self.ticket, "stale")
        self.click("workflow")
        self.click("waiting")
        self.click("pass", "c" * 64)
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_decide_gate_waits_for_the_original_manual_choice(self):
        self.alongside_waiting_gate("solo", "decide")
        self.attest(self.ticket, "stale")
        self.click("workflow")
        self.click("waiting")
        self.click("accept")
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_land_keeps_the_team_idle_until_its_own_receipt(self):
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("home")
        self.click("add", "Publish package")
        self.app.use(1, "publish")
        self.click("approve")
        self.attest(self.app.state("build")["ticket"])
        self.pin(self.app.state("waiting"), kind="land")
        self.start_sibling()
        self.assert_waiting(2)
        event = dict(request=base.token(), value=f"land {self.ticket} confirmed " + "d" * 64)
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})
        self.assertEqual(self.app.state("done")["completed"], 2)

    def request_free_build(self, earlier_pipeline="docs"):
        self.click("add", "Older draft")
        if earlier_pipeline != "docs":
            self.app.use(1, earlier_pipeline)
        self.parallel("Open queue")
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")
        self.click("append", "Package notes")
        self.app.state("open")
        self.click("workflow")
        self.click("builds")
        self.click("phase-build")

    def release_earlier(self):
        self.click("home")
        self.click("phases")
        self.click("select", "1")
        self.click("approve")

    def test_free_build_excludes_a_newly_released_earlier_phase(self):
        self.request_free_build()
        self.pin(self.app.state("build"), 3)
        self.assertEqual(self.subject["pipeline"], w.FREE_BUILD)
        self.release_earlier()
        self.assert_waiting(1)
        self.attest(self.ticket)
        self.assertEqual(self.app.state("open")["completed"], 3)

    def test_no_build_gate_opens_during_the_free_phase_readiness_check(self):
        self.request_free_build("release")
        self.owner.hold.add("work-3-1")
        self.app.until(lambda r: "work-3-1" in r["pending"])
        self.release_earlier()
        self.app.until(lambda r: "review-1-1" in r["pending"])
        for _ in range(2):
            report = self.app.step()
            self.assertNotIn("gate", report)
            self.assertEqual(report["pending"], ["work-3-1"])
        self.owner.replies["work-3-1"]["result"] = 1
        settled = set()
        for _ in range(2):
            report = self.app.state("build")
            settled.add(report["build_task"])
            self.attest(report["ticket"])
        self.assertEqual(settled, {1, 3})
        self.assertEqual(self.app.state("open")["completed"], 3)

    def baseline(self, number):
        event = dict(request=base.token(), value=f"baseline {number} 1 " + "a" * 64 + " out.rs old.rs")
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})

    def test_the_build_subject_has_a_shared_file_baseline(self):
        self.release()
        self.baseline(1)
        self.pin(self.app.state("build"))
        self.start_sibling()
        self.assert_waiting(2)
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_the_parallel_task_has_a_shared_file_baseline(self):
        self.release()
        self.pin(self.app.state("build"))
        self.start_sibling("release")
        self.baseline(2)
        self.assert_waiting(2)
        self.attest(self.ticket)
        next_build = self.app.state("build")
        self.assertEqual(next_build["build_task"], 2)
        self.attest(next_build["ticket"])
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_exhaustion_allows_receipts_but_no_new_reservation(self):
        self.independent_work()
        cap = len(self.owner.requests) + 1
        with patch.object(w, "EFFECTS", cap):
            self.assertEqual(self.step()["pending"], ["work-2-1"])
            report = self.step()
            self.assertEqual((report["status"], report["effects"], report["pending"]), ("build", cap, []))
            self.assertEqual(self.task(2)["state"], "queued")
            self.assertEqual(self.task(2)["index"], 1)
            self.assertTrue(self.step()["idle"])
            self.assertFalse(self.owner.calls)
            self.assertNotIn("review-2-1", self.owner.requests)
            self.attest(self.ticket)

    def test_an_urgent_phase_cannot_overtake_a_regular_build(self):
        self.release()
        self.pin(self.app.state("build"))
        self.click("phases")
        self.click("urgent-phase", "Inspect service status")
        self.assertTrue(self.task(2)["urgent"])
        self.assert_waiting(2)
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_an_urgent_build_excludes_both_earlier_and_later_regular_tasks(self):
        self.click("add", "Ordinary notes")
        self.click("approve")
        self.click("open", "1")
        self.click("park", "external Waiting for notes")
        self.click("home")
        self.click("designer")
        self.click("catalog")
        self.click("default", "release")
        self.click("home")
        self.click("phases")
        self.click("urgent-phase", "Prepare emergency package")
        self.pin(self.app.state("build"), 2)
        self.assertTrue(self.subject["urgent"])
        self.click("open", "1")
        self.click("unpark")
        self.click("home")
        self.parallel()
        self.click("add", "Update the index")
        self.app.use(3, "docs")
        self.click("approve")
        self.assert_waiting(1, 3)
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["completed"], 3)

    def test_only_released_parallel_work_runs_past_the_build(self):
        self.click("add", "Prepare client")
        self.app.use(1, "release")
        self.output(1, "src/client")
        self.click("add", "Same phase")
        self.click("approve")
        # Make #2 independently ready only after the gate has opened.
        self.click("open", "2")
        self.click("park", "external Wait for copy")
        self.click("home")
        self.pin(self.app.state("build"))
        self.click("open", "2")
        self.click("unpark")
        self.click("home")
        self.parallel()
        self.click("add", "Write notes")
        self.click("add", "[1] Document the accepted client")
        self.click("add", "Edit client code")
        self.output(5, "src/client/main.py")
        before = list(self.owner.requests)
        self.assertTrue(self.step()["idle"])
        self.assertEqual(list(self.owner.requests), before)
        self.click("approve")
        self.click("phases")
        self.click("extend", "Ordered")
        self.click("add", "Package all results")
        self.click("approve")
        self.drain_parallel(1)
        self.assertEqual(list(self.owner.requests)[len(before):], ["work-3-1", "review-3-1"])
        self.assertEqual(self.task(3)["state"], "accepted")
        for number in (2, 4, 5, 6):
            self.assertEqual(self.task(number)["state"], "queued")
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["completed"], 6)
        keys = list(self.owner.requests)
        for n in (2, 4, 5):
            self.assertLess(keys.index(f"review-{n}-1"), keys.index("work-6-1"))

    def test_second_gate_waits_without_hiding_ready_work_or_replacing_the_ticket(self):
        self.release()
        self.pin(self.app.state("build"))
        self.parallel("Second package")
        self.click("add", "Prepare another package")
        self.app.use(2, "release")
        self.click("approve")
        self.drain_parallel(0)
        self.assertIn("review-2-1", self.owner.requests)
        self.assertEqual(self.task(2)["state"], "queued")
        self.parallel()
        self.click("add", "Update the index")
        self.click("approve")
        self.drain_parallel(1)
        self.assertEqual(self.task(3)["state"], "accepted")
        self.assertNotIn("lead-2-1", self.owner.requests)
        self.assertEqual(self.app.sql("SELECT task FROM stage_run WHERE kind='build'"), [(1,)])
        self.attest(self.ticket)
        second = self.app.state("build")
        self.assertEqual(second["build_task"], 2)
        self.assertNotEqual(second["ticket"], self.ticket)
        self.attest(self.ticket, "stale")
        self.assertEqual(self.app.step()["ticket"], second["ticket"])
        self.attest(second["ticket"])
        self.assertEqual(self.app.state("done")["completed"], 3)

    def test_the_later_phase_controls_parallelism_even_when_it_owns_the_gate(self):
        self.click("add", "Edit older notes")
        self.parallel("Package")
        self.click("add", "Prepare package")
        self.app.use(2, "release")
        self.click("approve")
        self.pin(self.app.state("build"), 2)
        self.click("phases")
        self.click("select", "1")
        self.click("approve")
        self.drain_parallel(1)
        self.assertEqual(self.task(1)["state"], "accepted")
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_a_build_can_open_beside_delivered_work_only_after_its_uncertainty_clears(self):
        self.release()
        self.parallel()
        self.click("add", "Write notes")
        self.click("approve")
        self.owner.hold.update(("review-1-1", "work-2-1"))
        self.app.until(lambda r: set(r["pending"]) == self.owner.hold)
        self.owner.replies["review-1-1"]["result"] = 1
        self.owner.unknown = "work-2-1"
        self.assertNotIn("ticket", self.app.step())
        self.owner.unknown = None
        report = self.app.until(lambda r: r.get("gate") == "build", limit=3)
        self.assertEqual(report["pending"], ["work-2-1"])
        self.assertEqual(report["status"], "active")
        self.assertFalse(report["idle"])
        self.assertEqual(self.app.sql("SELECT state FROM stage_run WHERE id='work-2-1'"), [("delivered",)])
        self.pin(report)
        self.owner.replies["work-2-1"]["result"] = 1
        self.drain_parallel(1)
        self.assertIn("review-2-1", self.owner.requests)

    def independent_work(self):
        self.release()
        self.pin(self.app.state("build"))
        self.parallel()
        self.click("add", "Write notes")
        self.click("open", "2")
        self.click("assign", "2")  # Reuse the already open worker.
        self.click("home")
        self.click("approve")

    def test_build_evidence_can_arrive_before_the_independent_work_result(self):
        self.independent_work()
        self.owner.hold.add("work-2-1")
        for _ in range(2):
            report = self.step()
            self.assertEqual((report["status"], report["idle"], report["pending"]),
                             ("active", False, ["work-2-1"]))
        self.attest(self.ticket)
        self.attest(self.ticket, "stale")
        report = self.app.step()
        self.assertNotIn("gate", report)
        self.assertIn("work-2-1", report["pending"])
        self.assertNotIn("review-2-1", self.owner.requests)
        self.assertEqual(self.app.sql("SELECT state,evidence FROM stage_run WHERE id='build-1-1'"),
                         [("passed", "a" * 64)])
        self.owner.replies["work-2-1"]["result"] = 1
        self.assertEqual(self.app.state("done")["completed"], 2)

    def test_lost_reply_is_polled_in_a_fresh_guest_and_never_resubmitted(self):
        self.independent_work()
        self.owner.after = "work-2-1"
        with self.assertRaises(base.LostReply):
            self.app.step()
        original = self.owner.requests["work-2-1"]
        # The new process has only the checkpoint. It must ask about the
        # exact request even though no reply reached the original guest.
        code = """
import json, runpy, sys
from pathlib import Path
calls = []
def call(request):
    calls.append(request)
    return {"status": "unknown"}
report = runpy.run_path(sys.argv[1])["native_step"](Path(sys.argv[2]), call)
print(json.dumps([report, calls]))
"""
        child = subprocess.run([sys.executable, "-ISB", "-c", code, w.__file__, self.app.path],
                               check=True, capture_output=True, timeout=10)
        report, calls = json.loads(child.stdout)
        self.assert_gate(report)
        self.assertEqual(calls, [dict(op="receipt", request=original)])
        self.drain_parallel(1)
        self.assertEqual(self.app.sql("SELECT id FROM stage_run WHERE task=2 ORDER BY rowid"),
                         [("work-2-1",), ("review-2-1",)])
        self.attest(self.ticket)
        self.assertEqual(self.app.state("done")["effects"], len(self.owner.requests))

    def test_unknown_then_absent_is_blocked_without_submitting_work(self):
        self.independent_work()
        self.owner.unknown = "work-2-1"
        self.assertEqual(self.step()["pending"], ["work-2-1"])
        lookup, = self.owner.calls
        self.assertEqual(lookup["op"], "receipt")
        self.owner.unknown = None
        for _ in range(3):
            report = self.step()
            self.assertEqual(report["status"], "blocked")
            self.assertIn("Missing", report["reason"])
            self.assertEqual(self.owner.calls, [lookup])
        self.assertNotIn("work-2-1", self.owner.requests)
        self.assertEqual(self.app.sql("SELECT state FROM stage_run WHERE task=2"), [("missing",)])
