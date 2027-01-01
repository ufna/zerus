"""End-of-team reports from disposable WhiteWh checkpoints and a scripted owner."""

from contextlib import closing
from copy import deepcopy
import json
import sqlite3
import unittest

import test_findings
import test_whitewh as base
import whitewh as w


class Wrapup(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)

    def hidden(self):
        self.assertNotIn("wrapup", self.app.offers())
        self.app.click("wrapup", status="refused")

    def execution(self):
        data = json.loads(self.app.sql("SELECT data FROM team")[0][0])
        for key in ("screen", "page", "focus", "revision"):
            data.pop(key, None)
        return (data, self.app.sql("SELECT * FROM task ORDER BY number"),
                self.app.sql("SELECT * FROM attempt ORDER BY task,ordinal"),
                self.app.sql("SELECT * FROM stage_run ORDER BY rowid"), deepcopy(vars(self.app.owner)))

    def report(self, *private):
        app = self.app
        before = self.execution()
        app.click("wrapup")
        pages = []
        for _ in range(64):
            page = app.view()  # The contract fixture validates each rendered page.
            self.assertTrue(page["title"].endswith("Team report"))
            self.assertLessEqual(len(page["rows"]), 12)
            actions = set(app.offers())
            self.assertLessEqual(actions, {"home", "next", "prev"})
            self.assertIn("home", actions)
            self.assertEqual("prev" in actions, bool(pages))
            pages.append(page["rows"])
            text = json.dumps(page, ensure_ascii=False)
            for value in (*private, *app.owner.targets, *app.owner.handles):
                self.assertNotIn(value, text)
            if "next" not in actions:
                break
            app.click("next")
        else:
            self.fail("Report never reached its last page")
        for earlier in reversed(pages[:-1]):
            app.click("prev")
            self.assertEqual(app.view()["rows"], earlier)
        app.click("home")
        self.assertIn("wrapup", app.offers())
        self.assertEqual(self.execution(), before)
        return pages

    def entries(self, pages):
        records = []
        for page in pages:
            for index, row in enumerate(page):
                if row["label"].startswith("#"):
                    detail = page[index + 1]
                    records.append((row["label"], row["value"], detail["label"], detail["value"]))
        return records

    def test_unfinished_or_held_work_never_offers_a_final_report(self):
        self.hidden()
        self.app.click("add", "Revise onboarding")
        self.hidden()
        self.app.owner.votes["work-1-1"] = 2
        self.app.click("approve")
        self.app.until(lambda r: "work-1-1" in r["pending"])
        self.hidden()
        self.app.click("pause")
        self.app.state("paused")
        self.hidden()
        self.app.click("resume")
        self.app.state("blocked")
        self.hidden()

    def test_empty_closed_intake_has_nothing_to_report(self):
        for action in ("phases", "mode", "home", "approve", "phases", "close"):
            self.app.click(action)
        self.assertEqual(self.app.state("done")["completed"], 0)
        self.hidden()

    def test_auto_accepted_free_work_is_final_only_after_closing_intake(self):
        c = self.app.click
        c("phases")
        c("mode")
        c("auto", "1")
        c("home")
        c("auto-add", "Clarify the manual")
        self.assertEqual(self.app.state("open")["completed"], 1)
        self.hidden()
        c("phases")
        c("close")
        self.app.state("done")
        self.assertEqual(self.entries(self.report()), [
            ("#1  /  Phase 1", "Clarify the manual", "Attempt 1", "Work 2 → Review 4")])

    def test_every_title_appears_once_and_reverse_navigation_repeats_the_same_rows(self):
        titles = [f"Document setting {n:02}" for n in range(1, 31)]
        for title in titles:
            self.app.click("add", title)
        self.app.click("approve")
        self.assertEqual(self.app.state("done")["completed"], 30)
        # Enter from a middle page of Plan. Its cursor must not skip the
        # beginning of the report or crowd the navigation controls out.
        self.app.click("next")
        self.assertIn("prev", self.app.offers())
        pages = self.report()
        self.assertGreater(len(pages), 1)
        self.assertIn("30 of 30 accepted", str(pages[0]))
        self.assertTrue(pages[0][0]["value"].endswith("1 phase"))
        self.assertEqual([(key, title) for key, title, _, _ in self.entries(pages)],
                         [(f"#{n}  /  Phase 1", title) for n, title in enumerate(titles, 1)])

    def test_final_attempt_needs_its_own_pass_and_unchecked_work_is_explicit(self):
        c = self.app.click
        c("add", "Fix export")
        c("add", "Draft release notes")
        self.app.use(1, "code")
        self.app.use(2, "none")
        self.app.owner.votes["test-1-1"] = 4
        c("approve")
        self.assertEqual(self.app.state("done")["returns"], 1)
        pages = self.report()
        self.assertIn("1 returned", str(pages))
        jobs = self.entries(pages)
        self.assertEqual(jobs, [
            ("#1  /  Phase 1", "Fix export", "Attempt 2", "Work 2 → Review 4 → Test 3 → Lead 1"),
            ("#2  /  Phase 1", "Draft release notes", "Attempt 1", "Work 3 → No checks")])
        # A passed review from the returned attempt cannot fill this gap.
        self.assertEqual(self.app.sql("SELECT state FROM stage_run WHERE id='review-1-1'"), [("passed",)])
        with closing(sqlite3.connect(self.app.path)) as db, db:
            self.assertEqual(db.execute("DELETE FROM stage_run WHERE id='review-1-2'").rowcount, 1)
        missing, intact = self.entries(self.report())
        self.assertIn("Incomplete history", str(missing))
        self.assertNotIn("Review 4", str(missing))
        self.assertEqual(intact, jobs[1])

    def test_personal_decision_and_manual_build_are_distinct(self):
        c = self.app.click
        c("add", "Inspect a sample")
        c("add", "[1] Package the sample")
        self.app.use(1, "solo")
        self.app.use(2, "desktop")
        c("approve")
        first = self.app.state("waiting")
        self.hidden()
        c("workflow")
        c("waiting")
        c("accept")
        second = self.app.state("waiting")
        c("pass", "a" * 64)
        c("home")
        self.app.state("done")
        one, two = self.entries(self.report(first["ticket"], second["ticket"]))
        self.assertIn("Self-check", one[3])
        self.assertIn("Decision", one[3])
        self.assertIn("Manual build", two[3])

    def test_publication_requires_build_and_land_and_keeps_both_tickets_private(self):
        c = self.app.click
        c("designer")
        c("catalog")
        c("publication", "publish")
        c("home")
        c("add", "Publish examples")
        self.app.use(1, "publish")
        c("approve")
        build = self.app.state("build")["ticket"]
        self.hidden()
        receipt = dict(request=base.token(), value=build + " pass " + "a" * 64)
        self.assertEqual(w.notify(self.app.path, receipt), {"status": "applied"})
        land = self.app.state("waiting")["ticket"]
        self.hidden()
        receipt = dict(request=base.token(), value=f"land {land} confirmed " + "b" * 64)
        self.assertEqual(w.notify(self.app.path, receipt), {"status": "applied"})
        self.app.state("done")
        job, = self.entries(self.report(build, land))
        self.assertEqual(job[3], "Work 2 → Review 4 → Test 3 → Build → Lead 1 → Land")
        with closing(sqlite3.connect(self.app.path)) as db, db:
            self.assertEqual(db.execute("UPDATE stage_run SET evidence=NULL WHERE kind='build'").rowcount, 1)
        damaged, = self.entries(self.report(build, land))
        self.assertEqual(damaged[3], "Incomplete history")

    def test_a_claimed_continuation_needs_the_original_wait_and_resumed_send(self):
        self.app.click("add", "Explain error codes")
        self.app.click("approve")
        self.app.state("done")
        with w.store(self.app.path) as db:
            plan = w.Project(db)
            plan.tasks[1]["continuation"] = "work"
            plan.save()
        job, = self.entries(self.report())
        self.assertEqual(job[3], "Incomplete history")

    def test_resumed_work_omits_messages_answers_and_findings(self):
        case = test_findings.Findings()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.app = case.app
        c = self.app.click
        question, answer, finding = "Which source file?", "Only source.csv", "Checked confidential sample"
        case.release()
        c("open", "1")
        c("defer", "owner")
        c("home")
        case.answer("work-1-1", 6, question)
        self.app.state("parked")
        self.hidden()
        c("open", "1")
        c("question")
        c("answer", answer)
        c("home")
        case.answer("review-1-1", 1, finding)
        self.app.state("done")
        messages = [r["text"] for r in case.owner.requests.values() if r["op"] == "send"]
        self.assertIn(answer, str(messages))
        job, = self.entries(self.report(question, answer, finding, *messages))
        self.assertIn("Review 4", job[3])
        self.assertNotIn("Incomplete history", str(job))
        with case.w.store(self.app.path) as db:
            plan = case.w.Project(db)
            self.assertEqual(plan.tasks[1].pop("continuation"), "work")
            plan.save()
        damaged, = self.entries(self.report(question, answer, finding, *messages))
        self.assertEqual(damaged[3], "Incomplete history")

    def test_new_phase_invalidates_the_old_offer_and_reopens_a_combined_report(self):
        c = self.app.click
        c("add", "Initial guide")
        c("approve")
        self.app.state("done")
        old = self.app.form("wrapup")
        c("phases")
        c("extend", "Examples")
        self.assertEqual(w.command(self.app.path, old), {"status": "stale"})
        self.hidden()
        c("add", "[1] Add samples")
        c("approve")
        self.app.state("done")
        self.assertEqual([job[:2] for job in self.entries(self.report())],
                         [("#1  /  Phase 1", "Initial guide"), ("#2  /  Phase 2", "Add samples")])


if __name__ == "__main__":
    unittest.main()
