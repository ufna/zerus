"""Offline proposal comparison uses the same slot assignments as the provider."""
from copy import deepcopy
import json
from pathlib import Path
import re
import shutil
import subprocess
import unittest

if __package__:
    from . import whitewh
else:
    import whitewh


def task(text, owner=2, pipeline="docs", deps=()):
    return dict(text=text, criteria="Show an example", owner=owner, pipeline=pipeline,
                minutes=30, deps=list(deps))


def plan():
    return dict(format="whitewh.team/1", name="Search", goal="Find notes",
                members=["Manager", "Developer", "Writer", "Editor"], phases=[
                    dict(name="Draft", barrier=True, tasks=[
                        task("Find by title", pipeline="code"), task("Write help", 3, deps=[1])]),
                    dict(name="Verify", barrier=True, tasks=[task("Check help", 2, "check", [1])])])


@unittest.skipUnless(shutil.which("node"), "Proposal comparison requires Node")
class Changes(unittest.TestCase):
    def compare(self, *cases):
        for _, after, _ in cases:
            whitewh.validate_plan(after)
        # Plans are data on stdin. The trusted function runs as it does in the
        # editor closure, without relying on other page helpers or the DOM.
        source = Path(__file__).with_name("new_changes.js").read_text()
        script = '"use strict"; (() => {\n' + source + """
function freeze(value) {
  if (value && typeof value === "object") {
    Object.values(value).forEach(freeze);
    Object.freeze(value);
  }
  return value;
}
const cases = JSON.parse(require("node:fs").readFileSync(0, "utf8"),
  (k, v) => k === "minutes" && v === null ? NaN : v);
console.log(JSON.stringify(freeze(cases).map(args => planChanges(...args))));
})();
"""
        output = subprocess.check_output(["node", "-e", script], input=json.dumps(cases).encode(), timeout=10)
        results = json.loads(output)
        self.assertEqual(len(results), len(cases))
        for rows in results:
            for row in rows:
                self.assertEqual(set(row), {"label", "before", "after", "warning"})
                self.assertIs(type(row["warning"]), bool)
                for key in ("label", "before", "after"):
                    self.assertIsInstance(row[key], str)
        return results

    def test_changing_intake_or_the_open_phase_needs_visible_review(self):
        fixed = plan()
        stream = dict(fixed, intake="free")
        one = dict(stream, phases=stream["phases"][:1])
        opened, closed, moved = self.compare((fixed, stream, "en"),
                                             (stream, fixed, "ru"), (stream, one, "en"))
        self.assertEqual(opened[0]["after"], "Free queue in phase 2")
        self.assertEqual(closed[0]["after"], "Обычный план")
        self.assertEqual(moved[0]["after"], "Free queue in phase 1")
        self.assertTrue(all(rows[0]["warning"] for rows in (opened, closed, moved)))

    def test_key_order_ignored_and_changes_follow_team_slot_phase_task_order(self):
        old = plan()
        same = json.loads(json.dumps(old, sort_keys=True))
        new = dict(deepcopy(old), name="Library", goal="Find documents")
        new["members"][2] = "Guide author"
        new["phases"][1]["barrier"] = False
        unchanged, rows = self.compare((old, same, "ru"), (old, new, "en"))
        self.assertEqual(unchanged, [])
        self.assertEqual([r["label"] for r in rows],
                         ["Team name", "Goal", "Slot 3", "Phase 2", "Task #1", "Task #2"])
        self.assertIn("parallel", rows[3]["after"])
        self.assertIn("Test (Slot 3 “Guide author”)", rows[4]["after"])
        self.assertIn("Slot 3 “Guide author”", rows[5]["after"])
        self.assertTrue(all(r["warning"] for r in rows[2:]))

    def test_every_field_including_phase_global_number_and_literal_full_details(self):
        old = plan()
        new = deepcopy(old)
        job = new["phases"][0]["tasks"].pop()
        new["phases"][1]["tasks"].insert(0, job)
        job.update(text="Read <draft> & $&", details="Ж"*240, criteria="", minutes=1440,
                   owner=2, pipeline="none", deps=[])
        [row], [ru] = self.compare((old, new, "en"), (old, new, "ru"))
        self.assertEqual(row["label"], "Task #2")
        for token in ("Phase 1", "Draft", "Write help", "Slot 3", "Writer", "Show an example",
                      "30 min", "Review", "Slot 4", "#1", "Find by title"):
            self.assertIn(token, row["before"])
        for token in ("Task #2", "Phase 2", "Verify", job["text"], job["details"], "Slot 2", "Developer",
                      "1440 min", "No checks", "Not specified", "None"):
            self.assertIn(token, row["after"])
        self.assertEqual(ru["label"], "Задача №2")
        for token in ("Этап 2", "Слот 2", "Подробности", "1440 мин", "Без проверок"):
            self.assertIn(token, ru["after"])
        self.assertTrue(row["warning"] and ru["warning"])

    def test_real_routes_for_every_pipeline_from_three_to_sixteen_slots(self):
        cases, expected = [], []
        for size in range(3, 17):
            new = plan()
            new["members"] = [f"Label {i}" for i in range(1, size+1)]
            jobs = [task("Sample", owner, key) for owner in (2, size-1) for key in whitewh.CATALOG]
            new["phases"] = [dict(name="Checks", barrier=True, tasks=jobs)]
            old = deepcopy(new)
            for job in old["phases"][0]["tasks"]:
                job["minutes"] = 1
            cases.append((old, new, "en"))
            expected.append([[whitewh.executor(dict(job, routes=[0, 0, 0]), kind, size)
                              for kind in whitewh.CATALOG[job["pipeline"]] if kind not in whitewh.GATES]
                             for job in jobs])
        for rows, routes in zip(self.compare(*cases), expected):
            checks = [r["after"].splitlines()[-1] for r in rows]
            self.assertEqual([[int(n) for n in re.findall(r"Slot (\d+)", text)] for text in checks], routes)
            count = len(whitewh.CATALOG)
            self.assertEqual(len(set(checks[:count])), count)
            self.assertFalse(rows[0]["warning"])

    def test_add_remove_and_missing_criteria_are_visible(self):
        old, new = plan(), plan()
        new["phases"].pop()
        new["phases"][0]["tasks"][1]["criteria"] = ""
        removed, added = self.compare((old, new, "en"), (new, old, "ru"))
        self.assertEqual([r["label"] for r in removed], ["Phase 2", "Task #2", "Task #3"])
        self.assertTrue(all(r["warning"] for r in removed))
        self.assertEqual(removed[-1]["after"], "Not in plan")
        self.assertEqual(added[-1]["before"], "Нет в плане")
        self.assertTrue(added[-1]["warning"])

    def test_build_proof_changes_even_when_the_same_sessions_participate(self):
        old, new = plan(), plan()
        old["phases"][1]["tasks"][0]["pipeline"] = "release"
        new["phases"][1]["tasks"][0]["pipeline"] = "desktop"
        [row] = self.compare((old, new, "en"))[0]
        self.assertIn("Measured build", row["before"])
        self.assertIn("Manual build evidence", row["after"])
        self.assertTrue(row["warning"])

    def test_last_of_sixty_four_tasks_keeps_all_eight_dependencies(self):
        old = plan()
        old["phases"] = [dict(name=f"Phase {i+1}", barrier=True, tasks=[
            task(f"Item {i*8+j+1}") for j in range(8)]) for i in range(8)]
        new = deepcopy(old)
        new["phases"][-1]["tasks"][-1]["deps"] = list(range(56, 64))
        [row] = self.compare((old, new, "en"))[0]
        self.assertEqual(row["label"], "Task #64")
        for i in range(56, 64):
            self.assertIn(f"#{i} “Item {i}”", row["after"])
        self.assertTrue(row["warning"])

    def test_unfinished_edits_and_invisible_characters_do_not_hide_changes(self):
        old, new = plan(), plan()
        old["members"][1] = ""
        old["name"], new["name"] = "One\nTwo", r"One\u{a}Two"
        old["phases"][0]["tasks"][0].update(text="", details="x\u202ey", owner="", minutes=None,
                                            pipeline="__proto__")
        [rows] = self.compare((old, new, "en"))
        self.assertEqual(rows[0]["label"], "Team name")
        self.assertNotEqual(rows[0]["before"], rows[0]["after"])
        self.assertNotIn("\u202e", "".join(r["before"] for r in rows))
        row = next(r for r in rows if r["label"] == "Task #1")
        self.assertIn("Not specified", row["before"])
        self.assertIn("30 min", row["after"])


if __name__ == "__main__":
    unittest.main()
