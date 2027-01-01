"""One private operator answer to the member that asked during Work or Review."""

import unittest
from unittest.mock import patch

import test_brief
import test_findings
import test_whitewh as base
import whitewh as stock


WORK, REVIEW = "work-1-1", "review-1-1"
QUESTION = "Which fixture is authoritative?"
ANSWER = "Use the purple sample."
BASE, HEAD = "a" * 64, "b" * 64


class Questions(unittest.TestCase):
    def setUp(self):
        case = self.case = test_findings.Findings()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.w = case.w
        self.bind()

    def bind(self):
        self.app, self.owner = self.case.app, self.case.owner
        self.click, self.sql, self.task = self.app.click, self.app.sql, self.case.task

    def fresh(self):
        self.case.fresh()
        self.bind()

    def arm(self):
        self.click("open", "1")
        self.click("defer", "owner")
        self.click("home")

    def pin(self, key, status="applied"):
        proof = dict(request=base.token(), value=f"commit {key} {BASE} {HEAD}")
        self.assertEqual(self.w.notify(self.app.path, proof), {"status": status})

    def ask(self, key=WORK, question=QUESTION):
        self.case.answer(key, 6, question)
        self.assertEqual(self.owner.requests[key]["resultTextBytes"], 384)
        self.assertIn("6", self.owner.requests[key]["text"])
        report = self.app.state("parked")
        self.assertEqual(report["parked"], [1])
        self.assertEqual(self.task()["park"]["kind"], "owner")
        self.assertNotIn(question, str(report))
        self.click("open", "1")
        self.assertNotIn("unpark", self.app.offers())
        self.click("unpark", status="refused")
        self.click("question")
        self.assertTrue({"answer", "decline"} <= set(self.app.offers()))
        self.assertIn(question, "".join(r["value"] for r in self.app.view()["rows"]))

    def assert_private_reply(self, key, answer=ANSWER):
        resume = key + "-resume"
        request = self.owner.requests[resume]
        self.assertEqual(request["session"], self.owner.requests[key]["session"])
        self.assertIn(answer, request["text"])
        self.assertLessEqual(len(request["text"].encode()), 1024)
        for other, message in self.owner.requests.items():
            if other != resume:
                self.assertNotIn(answer, message.get("text", ""), other)

    def test_work_question_survives_restart_and_a_lost_resume_reply_with_a_pinned_result(self):
        self.case.release("code")
        self.arm()
        self.assertEqual(self.sql("PRAGMA user_version"), [(1101,)])
        with self.assertRaises(ValueError):
            stock.native_step(self.app.path, self.fail)
        self.ask()
        for a, b in ((1, 2), (2, 1)):
            self.w.migrate(self.app.path, {"from": a, "to": b})
            self.assertEqual(self.sql("PRAGMA user_version"), [(1100 + b,)])
            self.assertEqual(self.app.step()["status"], "parked")
        stale = self.app.form("decline")
        approval = self.click("answer", ANSWER)
        self.assertEqual(self.w.command(self.app.path, stale), {"status": "stale"})
        self.assertEqual(self.w.command(self.app.path, approval), {"status": "applied"})
        self.assertEqual(self.w.command(self.app.path, dict(approval, value="Other")), {"status": "refused"})
        resumed = self.owner.after = WORK + "-resume"
        with self.assertRaises(base.LostReply):
            self.app.step()
        self.pin(WORK, "stale")
        self.pin(resumed)
        self.owner.unknown = resumed
        for _ in range(2):
            self.assertEqual(self.app.step()["pending"], [resumed])
            self.assertEqual(self.owner.calls, [dict(op="receipt", request=self.owner.requests[resumed])])
        self.owner.unknown = None
        self.app.state("done")
        self.assert_private_reply(WORK)
        self.assertEqual(self.sql("SELECT ordinal,slot,state FROM attempt"), [(1, 2, "accepted")])
        self.assertEqual(self.sql("SELECT state FROM stage_run WHERE kind='work' ORDER BY rowid"),
                         [("parked",), ("passed",)])
        for stage in ("review", "test", "lead"):
            self.assertIn(f"{BASE}..{HEAD}", self.owner.requests[f"{stage}-1-1"]["text"])
        self.assertEqual(self.w.outcome(self.app.path, approval), {"status": "applied"})

    def test_first_review_keeps_commit_pins_and_only_the_finding_reaches_correction(self):
        self.case.release()
        self.app.until(lambda r: WORK in r["pending"])
        self.assertNotIn("resultTextBytes", self.owner.requests[WORK])
        self.pin(WORK)
        self.click("pause")
        self.app.state("paused")
        self.arm()
        self.click("resume")
        self.ask(REVIEW)
        self.click("answer", ANSWER)
        self.case.answer(REVIEW + "-resume", 3, "Missing first row")
        self.app.state("done")
        self.assert_private_reply(REVIEW)
        for key in (REVIEW, REVIEW + "-resume"):
            self.assertIn(f"{BASE}..{HEAD}", self.owner.requests[key]["text"])
        correction = self.owner.requests["work-1-2"]
        self.assertNotIn("resultTextBytes", correction)
        self.assertIn("Missing first row", correction["text"])
        self.assertNotIn(QUESTION, correction["text"])
        self.assertNotIn(BASE, self.owner.requests["review-1-2"]["text"])
        self.assertNotIn("continuation", self.task())

    def test_busy_member_finishes_another_job_before_answer_and_verify_never_gets_it(self):
        for n in (1, 2):
            self.click("add", f"Check file {n}")
            self.click("open", str(n))
            self.click("pipeline", "solo" if n == 1 else "none")
            self.click("settings")
            self.click("routing")
            self.click("assign", "2")
            self.click("home")
        self.click("approve")
        self.arm()
        other = "work-2-1"
        self.owner.hold.add(other)
        self.case.answer(WORK, 6, QUESTION)
        self.app.until(lambda r: r.get("parked") == [1] and other in r["pending"])
        notices = self.w.groups(self.app.path, {"features": ["notices/1"]})["notices"]
        self.assertIn("question", str(notices).lower())
        self.assertNotIn(QUESTION, str(notices))
        self.click("open", "1")
        self.click("question")
        self.click("answer", ANSWER)
        self.app.step()
        self.assertNotIn(WORK + "-resume", self.owner.requests)
        self.owner.replies[other]["result"] = 1
        self.assertEqual(self.app.state("waiting")["gate"], "decide")
        self.assert_private_reply(WORK)
        self.assertIn("verify-1-1", self.owner.requests)
        self.assertNotIn("resultTextBytes", self.owner.requests[other])

    def test_decline_holds_and_manual_retry_does_not_inherit_the_question(self):
        self.case.release()
        self.arm()
        self.ask()
        self.click("decline")
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertNotIn(WORK + "-resume", self.owner.requests)
        self.assertEqual(self.sql("SELECT state FROM attempt"), [("held",)])
        if "retry" not in self.app.offers():
            self.click("open", "1")
        self.click("retry", "Check original scope")
        self.app.state("done")
        self.assertNotIn("resultTextBytes", self.owner.requests["work-1-2"])
        self.assertNotIn(QUESTION, self.owner.requests["work-1-2"]["text"])

    def test_no_result_text_and_invalid_questions_hold_without_resuming(self):
        for value in (None, "", " first", "trailing ", "two\nlines", "\u202e", "é" * 193, []):
            with self.subTest(value=value):
                self.fresh()
                self.case.release()
                self.arm()
                if value is None:
                    self.owner.votes[WORK] = 6
                else:
                    self.case.answer(WORK, 6, value)
                self.assertEqual(self.app.state("blocked")["held"], [1])
                self.assertNotIn("park", self.task())
                self.assertNotIn(WORK + "-resume", self.owner.requests)
                self.assertNotIn(REVIEW, self.owner.requests)

    def test_full_unicode_question_and_only_an_explicit_page_answer(self):
        self.case.release()
        self.arm()
        self.ask(question="測" * 128)
        for value in ("", " pad", "two\nlines", "\u2066", "a" * 97):
            self.click("answer", value, status="refused")
        surface = dict(surface="tab", selection=base.token(), member=self.owner.handles[1])
        self.click("answer", ANSWER, surface, status="refused")
        message = dict(request=base.token(), value=f"condition {base.token()} {self.w.now() + 60} met")
        self.assertEqual(self.w.notify(self.app.path, message), {"status": "stale"})
        self.assertEqual(self.app.step()["status"], "parked")
        answer = "答" * 96
        self.click("answer", answer)
        self.app.state("done")
        self.assert_private_reply(WORK, answer)

    def test_over_budget_utf8_answer_is_never_clipped(self):
        self.w.PLAN = test_brief.plan(test_brief.task(text="A" * 96, criteria="B" * 96, details="C" * 480))
        self.click("approve")
        self.arm()
        self.ask()
        self.click("answer", "🍂" * 96, status="refused")
        self.assertEqual(self.app.step()["status"], "parked")
        self.click("answer", ANSWER)
        self.app.state("done")
        self.assert_private_reply(WORK)
        self.assertIn("C" * 480, self.owner.requests[WORK + "-resume"]["text"])

    def test_long_review_still_has_room_for_an_answer_and_all_verdicts(self):
        self.w.PLAN = test_brief.plan(test_brief.task(text="я" * 96, criteria="b" * 96, details="c" * 462))
        self.click("approve")
        self.app.until(lambda r: WORK in r["pending"])
        self.click("pause")
        self.app.state("paused")
        self.arm()
        self.click("resume")
        self.ask(REVIEW)
        self.click("answer", "🍂" * 96, status="refused")
        self.click("answer", ANSWER)
        self.app.state("done")
        self.assert_private_reply(REVIEW)
        sent = self.owner.requests[REVIEW + "-resume"]["text"]
        for value in ("я" * 96, "b" * 96, "c" * 462, "1 pass, 0 fail, 2 blocked, 3 gaps, 4 tests, 5 scope"):
            self.assertIn(value, sent)

    def test_no_implicit_consent_on_a_legacy_program_or_a_draft(self):
        with patch.object(base, "w", stock):
            self.click("add", "Review proposal")
            self.click("open", "1")
            self.click("defer", "owner", status="refused")
            self.click("home")
            self.click("approve")
            self.click("open", "1")
            self.click("defer", "owner", status="refused")
            self.assertEqual(self.sql("PRAGMA user_version"), [(1,)])
        self.click("park", "owner", status="refused")
        self.click("defer", "owner extra", status="refused")
        self.assertEqual(self.sql("PRAGMA user_version"), [(1001,)])
        self.owner.votes[WORK] = 6
        self.app.state("blocked")
        self.assertNotIn("resultTextBytes", self.owner.requests[WORK])
        self.assertNotIn("park", self.task())

    def test_deferral_needs_one_extra_operation(self):
        self.case.release()
        self.click("open", "1")
        with self.w.store(self.app.path) as db:
            p = self.w.Project(db)
            p.meta.update(targets=self.owner.targets, effects=self.w.EFFECTS - p.estimate())
            p.save()
        self.click("defer", "owner", status="refused")
        self.assertNotIn("may_wait", self.task())
        self.assertEqual(self.sql("PRAGMA user_version"), [(1001,)])
        self.assertFalse(self.owner.requests)

    def test_owner_can_allow_the_first_question_before_any_scheduler_tick(self):
        self.click("add", "Prepare examples")
        self.click("open", "1")
        self.click("pipeline", "docs")
        self.click("ask")
        self.click("preview")
        self.assertIn("6 ask the owner", str(self.app.view()))
        self.click("pass")
        self.assertNotIn("6 ask the owner", str(self.app.view()))
        self.click("task")
        self.click("disarm")
        self.click("ask")
        self.click("home")
        self.assertFalse(self.owner.requests)
        self.click("approve")
        self.ask()
        self.click("answer", ANSWER)
        self.app.state("done")
        self.assert_private_reply(WORK)

    def test_dependent_draft_keeps_all_controls_within_the_action_limit(self):
        for item in ("Prepare examples", "Publish examples"):
            self.click("add", item)
        self.click("open", "2")
        controls = self.app.offers()
        self.assertLessEqual(len(controls), 8)
        self.assertTrue({"links", "ask", "settings", "preview", "home"} <= set(controls))
        self.click("settings")
        self.click("routing")
        self.assertIn("assign", self.app.offers())

    def replace_session(self):
        # A same-revision replacement must never receive the original member's answer.
        with self.w.store(self.app.path) as db:
            data = self.w.team(db)
            data["sessions"]["2"] = self.owner.handles[2]
            db.execute("UPDATE team SET data=?", (self.w.encode(data),))

    def test_ineligible_before_answer_if_bound_session_changes(self):
        self.case.release()
        self.arm()
        self.ask()
        form = self.app.form("answer", ANSWER)
        self.replace_session()
        self.assertNotIn("answer", self.app.offers())
        self.assertNotIn(QUESTION, str(self.app.view()))
        self.assertEqual(self.w.command(self.app.path, form), {"status": "refused"})
        self.assertEqual(self.app.step()["status"], "parked")
        self.assertNotIn(WORK + "-resume", self.owner.requests)

    def test_restart_rechecks_original_question_and_session_before_sending(self):
        for change in ("session", "question"):
            with self.subTest(change=change):
                self.fresh()
                self.case.release()
                self.arm()
                self.ask()
                self.click("answer", ANSWER)
                self.assertEqual(self.task()["state"], "queued")
                if change == "session":
                    self.replace_session()
                else:
                    with self.w.store(self.app.path) as db:
                        db.execute("UPDATE stage_run SET result_text='Different question?' WHERE id=?", (WORK,))
                # Reopen the private checkpoint in a fresh program instance.
                reloaded = test_findings.variant()
                report = reloaded.native_step(self.app.path, self.fail)
                self.assertEqual(report["held"], [1])
                self.assertNotIn(ANSWER, str(self.task()))
                self.assertNotIn(WORK + "-resume", self.owner.requests)

    def test_standby_and_already_dispatched_work_cannot_opt_in(self):
        self.click("add", "Prepare examples")
        self.click("open", "1")
        self.click("settings")
        self.click("routing")
        self.click("standby", "3")
        self.click("home")
        self.click("approve")
        self.click("open", "1")
        self.click("defer", "owner", status="refused")
        self.app.until(lambda r: WORK in r["pending"])
        self.click("defer", "owner", status="refused")
        self.assertNotIn("resultTextBytes", self.owner.requests[WORK])
        self.assertEqual(self.sql("PRAGMA user_version"), [(1001,)])

    def test_owner_option_can_be_withdrawn_and_cannot_repeat_on_resume(self):
        self.case.release()
        self.arm()
        self.click("open", "1")
        self.click("disarm")
        self.app.state("done")
        self.assertNotIn("resultTextBytes", self.owner.requests[WORK])
        self.fresh()
        self.case.release()
        self.arm()
        self.ask()
        self.click("answer", ANSWER)
        self.click("defer", "owner", status="refused")
        self.owner.votes[WORK + "-resume"] = 6
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertFalse({"question", "answer", "unpark"} & set(self.app.offers()))
        self.assertNotIn("resultTextBytes", self.owner.requests[WORK + "-resume"])
        self.click("retry", "Continue after inspection")
        self.app.state("done")
        self.assert_private_reply(WORK)

    def test_lost_question_reply_and_answer_during_pause_do_not_dispatch(self):
        self.case.release()
        self.arm()
        self.owner.after = WORK
        with self.assertRaises(base.LostReply):
            self.app.until(lambda r: WORK in r["pending"])
        self.owner.replies[WORK].update(result=6, resultText=QUESTION)
        self.click("pause")
        self.assertEqual(self.app.state("paused")["parked"], [1])
        self.click("open", "1")
        self.click("question")
        self.click("answer", ANSWER)
        self.assertEqual(self.app.step()["status"], "paused")
        self.assertNotIn(WORK + "-resume", self.owner.requests)
        self.click("home")
        self.click("resume")
        self.app.state("done")
        self.assert_private_reply(WORK)

    def test_numeric_only_review_wait_is_held_even_if_work_passed(self):
        self.case.release()
        self.app.until(lambda r: WORK in r["pending"])
        self.click("pause")
        self.app.state("paused")
        self.arm()
        self.click("resume")
        self.owner.votes[REVIEW] = 6
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertNotIn("park", self.task())
        self.assertNotIn(REVIEW + "-resume", self.owner.requests)


if __name__ == "__main__":
    unittest.main()
