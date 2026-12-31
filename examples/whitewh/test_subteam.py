"""A sub-team uses one roster and journal. No product-specific host operation."""

import json
import unittest

import test_designer
import test_whitewh
import whitewh as w


class Subteam(unittest.TestCase):
    setUp = test_whitewh.WhiteWh.setUp
    step = test_whitewh.WhiteWh.step
    click = test_whitewh.WhiteWh.click
    view = test_whitewh.WhiteWh.view
    state = test_whitewh.WhiteWh.state
    until = test_whitewh.WhiteWh.until
    form = test_whitewh.WhiteWh.form
    offers = test_whitewh.WhiteWh.offers
    sql = test_whitewh.WhiteWh.sql
    use = test_whitewh.WhiteWh.use

    def prepare(self):
        c = self.click
        for n in range(1, 3):
            c("add", "Prepare part " + str(n))
            c("open", str(n))
            c("assign", "3")
            c("pipeline", "check")
            c("home")
        c("add", "[1,2] Summarize both parts")
        c("open", "3")
        c("settings")
        c("routing")
        c("subteam")

    def plan(self):
        return {n: json.loads(record) for n, record in self.sql("SELECT number,data FROM task")}

    def test_lead_handles_returns_and_reports_to_the_parent_with_its_own_review(self):
        self.prepare()
        c = self.click
        c("delegate", "1,2")
        self.assertIn("0 of 2 accepted", str(self.view()))
        self.assertFalse(self.owner.requests)
        c("home")
        f = test_designer.Fixture(self.path)
        self.assertIn("Sub-team lead", f.export()["tasks"][2]["route"])
        c("approve")
        self.owner.votes["lead-1-1"] = 3
        self.owner.hold.add("lead-2-1")
        self.until(lambda _: "lead-2-1" in self.owner.requests)
        self.assertNotIn("work-3-1", self.owner.requests)
        for key in ("lead-1-1", "lead-2-1"):
            self.assertEqual(self.owner.requests[key]["session"], self.owner.handles[1])
            self.assertIn("Decide for #3", self.owner.requests[key]["text"])
        self.owner.replies["lead-2-1"]["result"] = 1
        self.assertEqual(self.state("done")["completed"], 3)
        sends = self.owner.requests
        self.assertIn("work-1-2", sends)
        self.assertLess(list(sends).index("lead-1-2"), list(sends).index("work-3-1"))
        self.assertIn("Summarize 1,2", sends["work-3-1"]["text"])
        self.assertEqual(sends["work-3-1"]["session"], self.owner.handles[1])
        self.assertEqual(sends["review-3-1"]["session"], self.owner.handles[3])
        c("open", "2")
        c("history")
        c("subteam")
        self.assertIn("2 of 2 accepted", str(self.view()))
        self.assertNotIn("detach", self.offers())

    def test_attach_is_atomic_draft_only_and_detaching_restores_the_route(self):
        self.prepare()
        c = self.click
        c("delegate", "1,1", status="refused")
        c("delegate", "2,3", status="refused")
        c("delegate", "none", status="refused")
        prior = self.plan()
        saved = c("delegate", "1,2")
        self.assertEqual(w.command(self.path, saved), {"status": "applied"})
        self.assertNotIn("delegate", self.offers())
        self.assertEqual(self.sql("PRAGMA user_version"), [(501,)])
        c("detach")
        self.assertEqual(self.plan(), prior)
        c("home")
        c("approve")
        self.state("done")
        self.assertEqual(self.owner.requests["lead-1-1"]["session"], self.owner.handles[0])

    def test_conflict_self_check_and_change_of_parent_cannot_escape_phase_review(self):
        self.prepare()
        c = self.click
        c("home")
        c("open", "2")
        c("assign", "2")
        c("home")
        c("open", "3")
        c("settings")
        c("routing")
        c("subteam")
        c("delegate", "1,2", status="refused")
        self.assertNotIn("sublead", self.plan()[1])
        c("delegate", "1")
        c("task")
        c("assign", "3")
        c("home")
        self.assertNotIn("approve", self.offers())
        self.assertFalse(self.owner.requests)

    def test_lost_lead_receipt_stays_unsettled_and_parent_cannot_report(self):
        self.prepare()
        self.click("delegate", "1,2")
        self.click("home")
        self.click("approve")
        self.owner.after = "lead-1-1"
        with self.assertRaises(test_whitewh.LostReply):
            self.state("done")
        self.owner.unknown = self.owner.after
        for _ in range(4):
            self.step()
        self.assertNotIn("work-3-1", self.owner.requests)
        self.owner.unknown = None
        self.state("done")

    def test_template_remaps_the_whole_draft(self):
        self.prepare()
        c = self.click
        c("delegate", "1,2")
        c("home")
        c("designer")
        c("templates")
        c("save", "Pair")
        c("apply", "Pair")
        self.assertEqual(self.plan()[6]["children"], [4, 5])
        self.assertEqual(self.plan()[4]["parent"], 6)
        self.assertEqual(self.plan()[1]["parent"], 3)
        c("open", "6")
        c("settings")
        self.assertNotIn("remove", self.offers())

    def test_longest_correction_with_eight_children_fits_the_send_contract(self):
        task = dict(n=64, ordinal=10, text="x"*96, criteria="y"*12, note="z"*32,
                    children=list(range(56, 64)))
        w.validate_task(task)
        wire = w.prompt(task, "work")
        self.assertLessEqual(len(wire.encode()), 256)
        self.assertIn("56,57,58,59,60,61,62,63", wire)
        self.assertIn(task["note"], wire)

    def with_outputs(self):
        self.prepare()
        self.click("delegate", "1,2")
        for n in ("1", "2"):
            self.click("home")
            self.click("open", n)
            self.click("settings")
            self.click("output", "paths src/api" if n == "1" else "paths src/api/proof.py")
        self.click("home")
        self.click("approve")

    def test_explicit_replacement_after_lost_lead_retains_output_and_requires_a_new_attempt(self):
        self.with_outputs()
        self.owner.reject["start-2"] = "session"
        c = self.click
        self.assertEqual(self.state("blocked")["held"], [1])
        self.assertNotIn("work-2-1", self.owner.requests)
        c("open", "1")
        c("settings")
        c("routes", "0 0 1", status="refused")
        c("routing")
        c("stage", "lead 1", status="refused")
        c("subteam")
        for conflict in ("2", "3", "4"):
            c("replace", conflict, status="refused")
        c("replace", "1")
        self.assertNotIn("replace", self.offers())
        self.assertEqual(self.state("blocked")["held"], [1])
        self.assertNotIn("work-2-1", self.owner.requests)
        c("task")
        c("retry", "Rerun the same checks")
        self.assertEqual(self.state("done")["completed"], 3)
        for key in ("lead-1-2", "lead-2-1", "work-3-1"):
            self.assertEqual(self.owner.requests[key]["session"], self.owner.handles[0])

    def test_unknown_lead_result_keeps_the_module_locked_and_cannot_be_replaced(self):
        self.with_outputs()
        self.owner.after = "lead-1-1"
        with self.assertRaises(test_whitewh.LostReply):
            self.state("done")
        self.owner.unknown = self.owner.after
        self.step()
        self.click("open", "2")
        self.assertIn("Output held by #1 / src/api", str(self.view()))
        self.assertNotIn("work-2-1", self.owner.requests)
        self.click("history")
        self.click("subteam")
        self.click("replace", "1", status="refused")
        self.owner.unknown = None
        self.assertEqual(self.state("done")["completed"], 3)


if __name__ == "__main__":
    unittest.main()
