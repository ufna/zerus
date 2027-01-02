"""Desktop and Designer timing comparisons over an isolated WhiteWh projection."""

import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import uuid

import designer
from test_designer import Fixture
import whitewh


class Profile(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fixture = Fixture(Path(tmp.name).resolve() / "checkpoint")

    def snapshot(self):
        data = self.fixture.export()
        designer.include_timing(data, self.fixture.path, designer.PROGRAM.read_bytes())
        return data

    def page(self):
        return self.fixture.request(dict(designer.PAGE, op="view"))["view"]

    def compare(self):
        self.fixture.click("workflow")
        self.fixture.click("profile")
        self.fixture.click("task-times")
        return self.page()["rows"][1:]

    def test_desktop_profiles_all_tasks_in_number_order_and_opens_last_card(self):
        f = self.fixture
        f.click("workflow")
        f.click("profile")
        self.assertNotIn("task-times", {a["id"] for a in self.page()["actions"]})
        f.click("home")
        for n in range(1, 65):
            f.click("add", f"Task {n}")
        self.compare()
        seen = []
        while True:
            page = self.page()
            rows = page["rows"][1:]
            self.assertLessEqual(len(rows), whitewh.PAGE)
            for row in rows:
                self.assertIn("Draft", row["value"])
                self.assertIn("Work — against 15 min planned", row["value"])
                seen.append(row["label"])
            if "next" not in {a["id"] for a in page["actions"]}:
                break
            f.click("next")
        self.assertEqual(seen, [f"#{n} / Phase 1 / Task {n}" for n in range(1, 65)])
        f.click("prev")
        f.click("next")
        self.assertEqual(self.page()["rows"][-1]["label"], seen[-1])
        f.click("open", 64)
        self.assertIn("Task 64", str(self.page()))
        self.assertFalse(f.owner.requests)

    def test_desktop_compares_work_across_phases_separately_from_checks_and_gates(self):
        self.release()
        rows = self.compare()
        self.assertIn("#1 / Phase 1", rows[0]["label"])
        self.assertIn("#2 / Phase 2", rows[1]["label"])
        self.assertIn("Work 70s against 3 min planned (110s under)", rows[1]["value"])
        self.assertIn("including 40s from earlier attempts", rows[1]["value"])
        self.assertIn("Checks 20s, gates —", rows[1]["value"])
        self.assertIn("Work 120s against 2 min planned (on estimate)", rows[2]["value"])
        self.assertIn("Checks 20s, gates 60s", rows[3]["value"])
        self.assertNotIn("2000000", str(rows))
        self.fixture.click("profile")
        members = self.page()["rows"][3:]
        self.assertEqual([r["label"] for r in members], list(whitewh.ROLES))
        self.assertIn("17 min planned, Work 300s", members[1]["value"])
        self.assertIn("5 min planned, Work 110s", members[2]["value"])
        with whitewh.store(self.fixture.path) as db:
            db.execute("UPDATE stage_run SET ended=started+130 WHERE id='work-3-1'")
        self.fixture.click("task-times")
        self.assertIn("10s over", self.page()["rows"][3]["value"])

    def test_task_card_compares_all_finished_work_with_the_plan(self):
        self.release()
        f = self.fixture
        f.click("open", 2)
        plan = lambda: next(r["value"] for r in self.page()["rows"] if r["label"] == "Plan")
        self.assertIn("3 minutes  /  Work 70s finished", plan())
        with whitewh.store(f.path) as db:
            db.execute("UPDATE stage_run SET ended=started-1 WHERE id='work-2-1'")
        self.assertIn("Work timing incomplete", plan())
        self.assertNotIn("70s", plan())

    def test_desktop_distinguishes_pending_reversed_and_zero_duration(self):
        f = self.fixture
        f.click("add", "In progress")
        f.owner.hold.add("review-1-1")
        f.click("approve")
        for _ in range(10):
            f.owner.reset()
            if "review-1-1" in whitewh.native_step(f.path, f.owner)["pending"]:
                break
        with whitewh.store(f.path) as db:
            db.execute("UPDATE stage_run SET ended=started WHERE kind='work'")
        row, = self.compare()
        self.assertIn("Work 0s", row["value"])
        self.assertIn("1 pending", row["value"])
        self.assertNotIn("under", row["value"])
        f.owner.replies["review-1-1"]["result"] = 1
        f.until("done")
        self.assertIn("900s under", self.page()["rows"][1]["value"])
        with whitewh.store(f.path) as db:
            db.execute("UPDATE stage_run SET ended=started-1 WHERE kind='work'")
        value = self.page()["rows"][1]["value"]
        self.assertIn("Work —", value)
        self.assertIn("Incomplete timing", value)
        self.assertNotIn("under", value)
        f.click("profile")
        self.assertIn("— elapsed, incomplete timing", self.page()["rows"][4]["value"])
        f.click("task-times")
        f.click("open", 1)
        f.click("history")
        self.assertIn("Unavailable", self.page()["rows"][2]["value"])

    def test_desktop_withholds_final_comparisons_for_incomplete_serial_history(self):
        self.release()
        with whitewh.store(self.fixture.path) as db:
            db.execute("UPDATE stage_run SET started=started-1 WHERE id='review-1-1'")
            db.execute("DELETE FROM stage_run WHERE id IN ('work-2-1','review-3-1')")
        for row in self.compare()[:3]:
            self.assertIn("Incomplete timing", row["value"])
            self.assertNotIn("under", row["value"])

    def release(self):
        f = self.fixture
        f.click("add", "Initial release")
        f.click("approve")
        f.until("done")
        f.click("phases")
        f.click("extend", "Corrections")
        for n, title, minutes in [(2, "[1] Text", 3), (3, "Images", 2), (4, "[2,3] Publish", 2)]:
            f.click("add", title)
            f.click("open", n)
            if n == 4:
                f.click("pipeline", "release")
            f.click("settings")
            f.click("minutes", minutes)
            f.click("home")
        f.click("approve")
        f.owner.votes["review-2-1"] = 4
        f.until("build")
        with whitewh.store(f.path) as db:
            ticket = whitewh.team(db)["gate"]["ticket"]
        event = dict(request=uuid.uuid4().hex, value=ticket + " pass " + "a" * 64)
        self.assertEqual(whitewh.notify(f.path, event), {"status": "applied"})
        f.until("done")
        # Deterministic intervals in seconds. Text overlaps Images. Only
        # 130..155, 180..200 and 250..260 are uncovered in the second phase.
        times = {
            "work-1-1": (-300, -120), "review-1-1": (-120, -100),
            "work-2-1": (0, 40), "review-2-1": (40, 50), "work-2-2": (60, 90), "review-2-2": (90, 100),
            "work-3-1": (10, 130), "review-3-1": (155, 180), "work-4-1": (200, 240),
            "review-4-1": (240, 250), "build-4-1": (260, 320), "lead-4-1": (320, 330),
        }
        with whitewh.store(f.path) as db:
            for name, (start, end) in times.items():
                count = db.execute("UPDATE stage_run SET started=?, ended=? WHERE id=?",
                                   (2000000000 + start, 2000000000 + end, name)).rowcount
                self.assertEqual(count, 1, name)
        return self.snapshot()

    def profile(self, data, number=1):
        if not shutil.which("node"):
            self.skipTest("Phase comparison requires Node")
        source = (designer.HERE / "profile.js").read_text() + """
const input = JSON.parse(require("node:fs").readFileSync(0,"utf8"));
const before = JSON.stringify(input);
const {tasks,phases,roles} = input.data;
const phase = phaseProfile(tasks, phases, input.number, roles.map(r => r.label));
const graph = schedule(tasks, phases);
if (JSON.stringify(input)!==before) throw new Error("Changed the snapshot");
console.log(JSON.stringify({graph, ...phase}));
"""
        raw = json.dumps(dict(data=data, number=number)).encode()
        return json.loads(subprocess.check_output(["node", "-e", source], input=raw, timeout=10))

    def test_only_phase_relative_starts_are_exported(self):
        data = self.release()
        spans = [task["timing"]["spans"] for task in data["tasks"]]
        self.assertEqual([group[0]["offset"] for group in spans], [0, 0, 10, 200])
        self.assertNotIn("2000000000", designer.canonical(spans))
        self.assertNotIn("started", designer.canonical(spans))
        self.assertNotIn(b"/*PROFILE_JS*/", designer.render(data))

    def test_paths_retries_member_slots_and_overlapping_waits(self):
        result = self.profile(self.release(), 2)
        self.assertEqual(result["graph"]["chain"], [1, 2, 4])
        self.assertEqual(result["graph"]["duration"], 20)
        self.assertEqual(result["planned"]["chain"], [2, 4])
        self.assertEqual(result["planned"]["duration"], 5)
        self.assertEqual(result["workOnPath"], 110)
        self.assertEqual(result["measured"]["chain"], [3, 4])
        self.assertEqual(result["measured"]["duration"], 265)
        self.assertEqual((result["window"], result["gaps"]), (330, 55))
        self.assertEqual((result["rework"], result["gates"]), (40, 60))
        self.assertEqual(result["longestCheck"]["task"], 3)
        self.assertEqual([m["work"] for m in result["members"]], [None, 120, 110, None])
        self.assertEqual([m["checks"] for m in result["members"]], [10, None, None, 55])
        self.assertEqual([m["estimate"] for m in result["members"]], [0, 2, 5, 0])

    def test_missing_pending_and_reversed_clock_have_no_final_path(self):
        f = self.fixture
        f.click("add", "First")
        draft = self.profile(f.export())
        self.assertIsNone(draft["workOnPath"])
        self.assertIsNone(draft["window"])
        f.click("approve")
        f.owner.hold.add("review-1-1")
        for _ in range(10):
            f.owner.reset()
            if "review-1-1" in whitewh.native_step(f.path, f.owner)["pending"]:
                break
        data = self.snapshot()
        self.assertEqual(data["tasks"][0]["timing"]["pending"], 1)
        self.assertIsNone(self.profile(data)["measured"])
        f.owner.replies["review-1-1"]["result"] = 1
        f.until("done")
        with whitewh.store(f.path) as db:
            db.execute("UPDATE stage_run SET ended=started-1 WHERE kind='work'")
        data = self.snapshot()
        timing = data["tasks"][0]["timing"]
        self.assertTrue(timing["spans"][0]["unavailable"])
        self.assertEqual(timing["pending"], 0)
        self.assertIsNone(self.profile(data)["measured"])

    def test_overlapping_serial_stages_and_missing_review_withhold_final_measurements(self):
        self.release()
        for change in (
                "UPDATE stage_run SET started=started-1 WHERE id='review-1-1'",
                "DELETE FROM stage_run WHERE id='review-1-1'"):
            with whitewh.store(self.fixture.path) as db:
                db.execute(change)
            data = self.snapshot()
            self.assertTrue(data["tasks"][0]["timing"]["incomplete"])
            result = self.profile(data)
            self.assertIsNone(result["measured"])
            self.assertIsNone(result["gaps"])

    def test_earlier_dependency_cannot_still_be_in_review(self):
        self.release()
        with whitewh.store(self.fixture.path) as db:
            db.execute("UPDATE stage_run SET ended=2000000201 WHERE id='review-3-1'")
        data = self.snapshot()
        self.assertTrue(data["tasks"][3]["timing"]["incomplete"])
        self.assertIsNone(self.profile(data, 2)["measured"])

    def test_actual_slot_survives_reassignment_and_new_drafts_have_no_history(self):
        data = self.release()
        # A previous author keeps their recorded work. The current assignee
        # owns the estimate. A new task has neither a slot nor any measurements.
        data["tasks"][1]["timing"]["spans"][0]["slot"] = 1
        data["tasks"].append(dict(id=5, owner=None, state="Draft", phase=2, minutes=8, deps=[4]))
        result = self.profile(data, 2)
        first, *_, added = result["members"]
        self.assertEqual((first["estimate"], first["work"]), (0, 40))
        self.assertEqual(result["members"][2]["work"], 70)
        self.assertEqual((added["estimate"], added["work"]), (8, None))
        self.assertEqual(result["planned"]["chain"], [2, 4, 5])
        self.assertIsNone(result["workOnPath"])
        self.assertIsNone(result["measured"])
        self.assertIsNone(result["gaps"])

    def test_zero_seconds_and_older_snapshots_without_offsets(self):
        data = self.release()
        for span in data["tasks"][0]["timing"]["spans"]:
            span.update(seconds=0, offset=0)
        current = self.profile(data)
        self.assertEqual((current["workOnPath"], current["window"], current["gaps"]), (0, 0, 0))
        self.assertEqual(current["measured"]["chain"], [1])
        for span in data["tasks"][0]["timing"]["spans"]:
            del span["offset"]
        previous = self.profile(data)
        self.assertEqual(previous["workOnPath"], 0)
        self.assertIsNone(previous["gaps"])


if __name__ == "__main__":
    unittest.main()
