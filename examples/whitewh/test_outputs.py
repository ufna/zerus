"""Output scheduling against a disposable team and deterministic member receipts."""
import unittest

import test_designer
import test_whitewh as base
import whitewh as w


class Outputs(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.owner, self.click = self.app.owner, self.app.click
        self.count = 0

    def add(self, output, worker=None):
        self.count += 1
        self.click("add", f"Job {self.count}")
        self.click("open", str(self.count))
        if worker:
            self.click("assign", str(worker))
        self.click("settings")
        self.click("output", output)
        self.click("home")

    def test_overlap_serializes_both_directions_and_keeps_corrections(self):
        self.add("paths README.md,src/api/input.rs")
        self.add("paths tools/run.py,src/api")
        self.add("paths src/apis/input.rs", 3)
        self.add("paths src/api/output.rs")
        self.click("open", "2")
        self.click("settings")
        self.assertIn("Shared outputs", str(self.app.view()))
        self.click("home")
        self.owner.hold.add("work-1-1")
        self.owner.votes["review-1-1"] = 4
        self.click("approve")
        self.app.until(lambda r: r["completed"] == 2)
        self.assertIn("Output held by #1 / src/api", str(self.app.view()))
        self.assertNotIn("work-2-1", self.owner.requests)
        self.assertIn("work-3-1", self.owner.requests)
        # A queued module does not claim all its descendants.
        self.assertIn("work-4-1", self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.app.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-1-2"), keys.index("work-2-1"))

    def test_held_module_protects_files_through_explicit_retry_and_migration(self):
        self.add("paths crates/db/src,src/test.rs")
        self.add("paths docs/test.md,crates/db/src/api.rs")
        self.owner.votes["work-1-1"] = 2
        self.click("approve")
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertIn("Output held by #1 / crates/db/src", str(self.app.view()))
        self.assertNotIn("start-3", self.owner.requests)
        for old, new in ((1, 2), (2, 1)):
            w.migrate(self.app.path, {"from": old, "to": new})
            self.assertEqual(self.app.sql("PRAGMA user_version"), [(500 + new,)])
            self.assertEqual(self.app.step()["status"], "blocked")
        self.click("open", "1")
        self.click("settings")
        self.assertNotIn("output", self.app.offers())
        self.click("task")
        self.click("retry", "Repair the index")
        self.app.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-1-2"), keys.index("work-2-1"))

    def test_advisories_never_exclude_but_narrow_entries_still_do(self):
        self.add("paths .,src,crates/db,client/src,.github,tools.py,Makefile,lore:docs")
        self.add("paths src/main.rs,crates/db/src,client/src/app.js,.github/workflows/test.yml")
        self.add("paths lore:docs", 3)
        self.add("paths Makefile")
        self.add("paths lore:other", 3)
        self.click("open", "1")
        self.assertIn("Advisory only ., src, crates/db, client/src, .github", str(self.app.view()))
        self.click("home")
        self.owner.hold.add("work-1-1")
        self.click("approve")
        self.app.until(lambda r: r["completed"] == 2)
        self.assertIn("work-2-1", self.owner.requests)
        self.assertIn("work-5-1", self.owner.requests)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertNotIn("work-4-1", self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.app.state("done")

    def test_busy_member_takes_no_claim_and_cannot_preempt_an_active_sibling(self):
        self.add("paths tests/a.py", 2)
        self.add("paths src/api", 2)
        self.add("paths src/api/mod.rs", 3)
        self.owner.hold.update(["work-1-1", "work-3-1"])
        self.click("approve")
        self.app.until(lambda r: set(r["pending"]) == self.owner.hold)
        self.owner.replies["work-1-1"]["result"] = 1
        self.app.until(lambda r: r["completed"] == 1)
        self.assertNotIn("work-2-1", self.owner.requests)
        self.assertIn("Output held by #3 / src/api", str(self.app.view()))
        self.owner.replies["work-3-1"]["result"] = 1
        self.app.state("done")

    def test_parked_before_and_after_first_work_and_dependency_cycle_guard(self):
        self.add("paths src/io")
        self.add("paths src/io/parse.py")
        self.add("paths src", 3)
        self.click("approve")
        self.click("open", "1")
        self.click("park", "external First")
        self.click("home")
        self.click("open", "2")
        self.click("defer", "task 1", status="refused")
        self.click("defer", "external Second")
        self.click("home")
        self.click("open", "3")
        self.click("park", "task 1")
        self.owner.votes["work-2-1"] = 6
        self.assertEqual(self.app.state("parked")["parked"], [1, 2, 3])
        self.click("home")
        self.click("open", "1")
        self.click("unpark")
        self.assertEqual(self.app.step()["status"], "parked")
        self.assertNotIn("work-1-1", self.owner.requests)
        self.click("home")
        self.click("open", "2")
        self.click("unpark")
        self.app.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-2-1"), keys.index("work-1-1"))
        self.assertLess(keys.index("review-1-1"), keys.index("work-3-1"))

    def test_exact_labels_stay_opaque_and_match_an_identical_file_in_a_list(self):
        self.add("src")
        self.add("src")
        self.add("src/shared.py", 3)
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1,)])
        self.add("paths src/shared.py,tests/shared.py", 1)
        self.owner.hold.update(["work-1-1", "work-3-1"])
        self.click("approve")
        self.app.until(lambda r: set(r["pending"]) == self.owner.hold)
        self.assertNotIn("start-1", self.owner.requests)
        self.assertIn("Output held by #3 / src/shared.py", str(self.app.view()))
        for key in self.owner.hold:
            self.owner.replies[key]["result"] = 1
        self.app.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-1-1"), keys.index("work-2-1"))

    def test_settings_validate_and_replace_atomically_even_at_form_limit(self):
        self.add("exact paths plain")
        self.click("open", "1")
        self.click("settings")
        initial = self.app.view()
        for value in ("/tmp/x", "a//b", "..", "foo/./x", "a/../b", "foo/", "x,y,", ",a", "a,,b", "a,a",
                      ".GiT/x", "c:/test", "foo*", "a, b", "a\\b", "lore:", "lore:a/x", "a,b,c,d,e,f,g,h,i",
                      "x"*89+".c"):
            self.click("output", "paths " + value, status="refused")
            self.assertEqual(self.app.view(), initial)
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1,)])
        self.click("output", "paths " + "x"*88 + ".c")
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(501,)])
        self.click("output", "Log, copy")
        self.assertIn({"label": "Output", "value": "Log, copy"}, self.app.view()["rows"])
        self.click("output", "-")
        self.assertIn({"label": "Output", "value": "No lock"}, self.app.view()["rows"])

    def test_templates_and_offline_designer_keep_path_semantics(self):
        self.add("paths src/api,client/src")
        self.add("paths src/api/command.rs")
        self.click("designer")
        self.click("templates")
        self.click("save", "API")
        self.click("apply", "API")
        fixture = test_designer.Fixture(self.app.path)
        snapshot = fixture.export()
        locks = [t["lock"] for t in snapshot["tasks"]]
        self.assertEqual(locks[:2], locks[2:])
        self.assertEqual(locks[2], "Paths src/api  /  Advisory only client/src")
        self.click("phases")
        self.click("barrier")
        self.click("home")
        self.click("approve")
        self.assertEqual(self.app.state("draft")["completed"], 2)
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-3-1"), keys.index("work-4-1"))
