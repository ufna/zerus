"""Approve real WhiteWh offers from a private queue without running the scheduler."""

from contextlib import closing
from copy import deepcopy
import json
import os
import sqlite3
import sys
import time
import unittest
from unittest.mock import patch

import attention
import configure
import control
import decisions
import test_control
import test_new_team
from whitewh import estimate_operations


class Estimate(unittest.TestCase):
    def test_partial_release_only_counts_remaining_sends_and_missing_starts(self):
        meta = dict(selected=1, roles=["lead", "w", "w", "w", "w", "r"], sessions={"2": "a", "4": "b"},
                    catalog={"docs": ["review"]}, phases=[{"released": True}, {"released": False},
                                                          {"released": False}])
        job = dict(owner=2, routes=[0, 0, 0], state="running", index=0, phase=1, pipeline="docs")
        jobs = [job, dict(job, state="queued", phase=2, owner=5), dict(job, state="queued", phase=3, owner=3)]
        pending = [dict(kind="start", slot=6)]
        # The in-flight job still needs review. The queued reviewer start is already charged.
        self.assertEqual(estimate_operations(meta, jobs, pending, phase_number=2), 4)
        self.assertEqual(estimate_operations(meta, jobs, pending, all_phases=True), 7)
        self.assertEqual(estimate_operations(meta, jobs, [], phase_number=2), 5)

    def test_notices_share_one_lead_start_and_do_not_spend_twice(self):
        meta = dict(selected=1, roles=["Lead", "Writer", "Editor", "Reviewer"], sessions={},
                    catalog={"docs": ["review"]}, phases=[{"released": False}])
        job = dict(owner=2, routes=[0, 0, 0], state="queued", index=0, phase=1, pipeline="docs")

        def cost(budgets, **updates):
            return estimate_operations(dict(meta, budgets=budgets, **updates), [job], [])

        auto = dict(minutes=1, auto=True)
        self.assertEqual(cost({"2": {"minutes": 1}, "3": auto}), 4)  # Slot 3 has never worked.
        self.assertEqual(cost({"2": auto}), 6)
        self.assertEqual(cost({"2": auto}, sessions={"1": "a"}), 5)
        self.assertEqual(cost({"2": auto, "4": auto}), 7)
        self.assertEqual(cost({"1": auto}), 4)
        self.assertEqual(cost({"1": auto, "2": auto}), 7)
        self.assertEqual(cost({"2": auto}, effects=123), 4)  # No room to start and notify the Lead.
        self.assertEqual(cost({"2": auto, "4": auto}, effects=122), 6)
        self.assertEqual(estimate_operations(dict(meta, budgets={"2": auto}), [job], [], consult=True), 6)
        self.assertEqual(cost({"2": auto}, unavailable=[1]), 4)
        self.assertEqual(cost({"2": auto}, inbox=[{"state": "read"}] * 32), 4)
        self.assertEqual(cost({"2": auto, "4": auto}, inbox=[{"state": "read"}] * 31), 6)
        issued = {"2": dict(auto, notice=1)}
        self.assertEqual(cost(issued, inbox=[{"state": "queued"}]), 6)
        self.assertEqual(cost(issued, inbox=[{"state": "running"}], sessions={"1": "a"}), 4)
        self.assertEqual(cost(issued, inbox=[{"state": "answered"}], sessions={"1": "a"}), 4)


def plan(first=2, second=1, pipeline="docs"):
    def job(n, owner):
        return test_new_team.task(f"Document section {n}", owner=owner, pipeline=pipeline,
                                  criteria=f"Check пример {n}", deps=[n - 1] if n > 1 else [],
                                  details="D" * 460 + f" End of section {n}")

    return dict(format="whitewh.team/1", name="Field guide", goal="Prepare the new reference",
                members=["Lead", "Writer", "Editor", "Reviewer"], phases=[
                    dict(name="Draft", barrier=True, tasks=[job(n, 2) for n in range(1, first + 1)]),
                    dict(name="Appendix", barrier=True,
                         tasks=[job(n, 3) for n in range(first + 1, first + second + 1)])])


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
class QueuePlans(unittest.TestCase):
    def install(self, data, limit=64):
        team = test_control.Control()
        self.addCleanup(team.doCleanups)
        team.setUp()
        program = team.root / "plan.py"
        program.touch(mode=0o600)
        program.write_bytes(configure.render(4, plan=data))
        team.scope.update(program=str(program), limit=limit)
        team.config.write_bytes(control.encode(team.scope))
        self.assertEqual(team.install()["status"], "active")
        # Initialize the seed in the sandbox. No session has been requested.
        seed = team.cli("run", "--steps", 1)
        self.assertEqual((seed["status"], seed["effects"], seed["pending"]), ("draft", 0, []))
        self.team = team
        self.checkpoint = team.operator / "data/checkpoint"
        self.operator = ("docs", team.operator)
        self.inputs = [self.operator]
        self.untouched()
        return team

    def untouched(self):
        self.assertEqual(self.team.calls, ["version", "--describe", "authorize"])
        self.assertEqual(self.team.cli("audit")["rows"], [])
        self.assertEqual(self.team.messages, [])

    def phases(self):
        with attention.snapshot(self.checkpoint) as db:
            return json.loads(db.execute("SELECT data FROM team").fetchone()[0])["phases"]

    def run_team(self):
        with patch.object(time, "sleep", return_value=None):
            return self.team.cli("run", "--steps", 32)

    def review(self, phase=None):
        report = attention.report(self.inputs, limit=40)
        kind = "plan" if phase is None else "draft"
        row = next(i for i, item in enumerate(report["rows"], 1) if item["kind"] == kind
                   and item["team"] == self.operator[0] and item.get("phase") == phase)
        return decisions.review(self.inputs, report["queueSha256"], row, "approve-plan" if phase is None else "approve")

    def resolve(self, proposal, *, outcome=False):
        return decisions.resolve(self.operator, proposal, proposal["scopeSha256"], outcome=outcome)

    def test_all_pages_and_one_exact_offer_release_only_this_team_before_any_dispatch(self):
        other = self.install(plan())
        before = self.checkpoint.read_bytes()
        data = plan()
        self.install(data)
        self.inputs.insert(0, ("other", other.operator))
        saved = self.checkpoint.read_bytes()
        with patch.object(control.session_host.Host, "__init__", side_effect=AssertionError):
            report = attention.report(self.inputs)
        self.assertEqual(self.checkpoint.read_bytes(), saved)
        self.assertEqual([(i["team"], i["kind"]) for i in report["rows"][:2]],
                         [("other", "plan"), ("docs", "plan")])
        self.assertNotIn("Document section", str(report))
        self.assertNotIn("пример", str(report))
        proposal = self.review()
        scope = proposal["scope"]
        pages = scope["pages"]
        self.assertEqual(scope["item"], report["rows"][1])
        self.assertEqual(scope["command"], {"id": "approve-plan"})
        authority = scope["authority"]
        self.assertEqual((authority["onePass"], authority["remaining"], authority["maxTextBytes"]), (9, 64, 1024))
        self.assertTrue(all(slot["existing"] for slot in authority["slots"]))
        self.assertEqual(scope["view"], pages[-1])
        self.assertGreaterEqual(len(pages), 3)
        for n, page in enumerate(pages, 1):
            self.assertEqual(page["rows"][0]["label"], f"Page {n} of {len(pages)}")
            choices = {a["id"] for a in page["actions"]}
            self.assertEqual("next" in choices, n < len(pages))
            self.assertEqual("approve-plan" in choices, n == len(pages))
        rows = [r for frame in pages for r in frame["rows"]]
        for n, task in enumerate((t for p in data["phases"] for t in p["tasks"]), 1):
            self.assertIn(task["criteria"], [r["value"] for r in rows])
            self.assertEqual("".join(r["value"] for r in rows if r["label"].startswith(f"#{n} details")),
                             task["details"])
        for secret in (*other.secrets, *self.team.secrets, str(other.root), str(self.team.root)):
            self.assertNotIn(secret, str(proposal))
        self.untouched()
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
        self.assertEqual([(p["released"], p["revision"]) for p in self.phases()],
                         [(True, pages[-1]["revision"] + 1)] * 2)
        self.untouched()
        self.assertEqual(self.run_team()["status"], "done")
        self.assertEqual([r["id"] for r in self.team.cli("audit")["rows"] if r["op"] == "send"],
                         ["work-1-1", "review-1-1", "work-2-1", "review-2-1", "work-3-1", "review-3-1"])
        self.assertEqual((other.operator / "data/checkpoint").read_bytes(), before)

    def test_one_parallel_phase_dispatches_only_the_jobs_in_the_selected_offer(self):
        data = plan(1, 1)
        data["phases"][1]["barrier"] = False
        data["phases"][1]["tasks"][0]["deps"] = []
        self.install(data, limit=4)
        proposal = self.review(2)
        self.assertEqual(proposal["scope"]["authority"]["onePass"], 4)
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.untouched()
        state = self.run_team()
        self.assertEqual((state["completed"], state["effects"]), (1, 4))
        self.assertEqual([r["id"] for r in self.team.cli("audit")["rows"]],
                         ["start-3", "work-2-1", "start-4", "review-2-1"])
        self.assertEqual([p["released"] for p in self.phases()], [False, True])

    def test_private_queue_can_approve_a_measured_phase_or_whole_plan(self):
        for phase in (1, None):
            with self.subTest(phase=phase):
                self.install(plan(1, 1, pipeline="release"))
                proposal = self.review(phase)
                self.assertEqual(self.resolve(proposal), {"status": "applied"})
                self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
                self.assertEqual([p["released"] for p in self.phases()], [True, phase is None])
                self.untouched()
                state = self.run_team()
                self.assertEqual((state["status"], state["build_task"]), ("build", 1))

    def test_individual_offer_selects_the_second_phase_and_preserves_its_barrier(self):
        self.install(plan(1, 8))
        proposal = self.review(2)
        scope = proposal["scope"]
        self.assertEqual(scope["item"]["phase"], 2)
        self.assertEqual(scope["command"], {"id": "approve"})
        self.assertEqual(len(scope["pages"]), 2)
        self.assertEqual(scope["pages"][-1], scope["view"])
        self.assertIn("Document section 9", str(scope["pages"][-1]))
        for n in range(2, 10):
            self.assertIn(f"Check пример {n}", str(scope["assignments"]))
        self.assertNotIn("Document section 1", str(scope["assignments"]))
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual([p["released"] for p in self.phases()], [False, True])
        self.assertNotIn("plan", [i["kind"] for i in attention.report(self.inputs)["rows"]])
        self.assertEqual(self.run_team()["completed"], 0)
        self.untouched()

    def test_cancel_retires_the_offer_and_a_second_open_invalidates_the_first(self):
        self.install(plan())
        # A previous viewer reached the last page. Review from the beginning.
        self.team.click("review-plan")
        self.team.click("next")
        self.team.click("next")
        proposal = self.review()
        self.assertEqual(proposal["scope"]["pages"][0]["rows"][0]["label"], "Page 1 of 3")
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "stale"})
        self.assertEqual(self.resolve(proposal), {"status": "stale"})
        self.team.click("home")
        proposal = self.review(1)
        self.team.cli("view")
        self.assertEqual(self.resolve(proposal), {"status": "stale"})
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()

    def test_an_omitted_or_changed_early_page_cannot_be_substituted_for_the_exact_review(self):
        self.install(plan())
        proposal = self.review()
        for truncate in (True, False):
            altered = deepcopy(proposal)
            pages = altered["scope"]["pages"]
            if truncate:
                del pages[0]
            else:
                pages[0]["rows"][-1]["value"] = "Misleading review"
            with self.assertRaises(control.Refused):
                self.resolve(altered)
            altered["scopeSha256"] = decisions.digest(altered["scope"])
            with self.assertRaises(control.Refused):
                self.resolve(altered)
        for field in ("phases", "assignments"):
            altered = deepcopy(proposal)
            altered["scope"][field].pop(0)
            altered["scopeSha256"] = decisions.digest(altered["scope"])
            with self.assertRaises(control.Refused):
                self.resolve(altered)
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()

    def test_historical_outcome_binds_the_original_review_after_the_team_has_run(self):
        self.install(plan())
        proposal = self.review()
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual(self.run_team()["status"], "done")
        sent = self.team.messages.copy()
        for field in ("pages", "assignments"):
            altered = deepcopy(proposal)
            if field == "pages":
                altered["scope"]["pages"][0]["rows"][-1]["value"] = "Different instructions"
            else:
                altered["scope"]["assignments"][0]["text"] = "Different task"
            altered["scopeSha256"] = decisions.digest(altered["scope"])
            with self.subTest(field=field), self.assertRaisesRegex(control.Refused, "different_review"):
                self.resolve(altered, outcome=True)
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
        self.assertEqual(self.team.messages, sent)

    def test_draft_digest_catches_an_earlier_assignment_change_without_a_revision_bump(self):
        self.install(plan())
        proposal = self.review()
        before = attention.report(self.inputs)
        # Simulate a replaced earlier page in this disposable checkpoint.
        with closing(sqlite3.connect(self.checkpoint)) as db, db:
            task = json.loads(db.execute("SELECT data FROM task WHERE number=1").fetchone()[0])
            task["details"] = "A different instruction"
            db.execute("UPDATE task SET data=? WHERE number=1", (json.dumps(task),))
        after = attention.report(self.inputs)
        self.assertEqual(before["teams"][0]["revision"], after["teams"][0]["revision"])
        self.assertNotEqual(before["rows"][0]["draftSha256"], after["rows"][0]["draftSha256"])
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            decisions.review(self.inputs, before["queueSha256"], 1, "approve-plan")
        with self.assertRaises(control.Refused):
            self.resolve(proposal)
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()

    def test_lead_recommendation_and_later_session_history_exclude_initial_approval(self):
        self.install(plan())
        report = attention.report(self.inputs)
        self.team.click("designer")
        self.team.click("suggest")
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            decisions.review(self.inputs, report["queueSha256"], 1, "approve-plan")
        self.assertNotIn("plan", [i["kind"] for i in attention.report(self.inputs)["rows"]])
        self.untouched()
        self.assertEqual(self.run_team()["status"], "draft")
        self.assertIn("recommendation", [i["kind"] for i in attention.report(self.inputs)["rows"]])
        self.team.click("dismiss")
        self.team.click("home")
        kinds = [i["kind"] for i in attention.report(self.inputs)["rows"]]
        self.assertEqual(kinds, ["draft", "draft"])
        self.assertEqual(len(self.team.messages), 1)
        self.assertFalse(any(p["released"] for p in self.phases()))

    def test_phase_grant_includes_possible_automatic_notice_while_work_is_pending(self):
        for limit in (4, 6):
            with self.subTest(limit=limit):
                self.install(plan(1, 1), limit=limit)
                for command in ("workflow", "operations", "budgets"):
                    self.team.click(command)
                self.team.click("limit", "2 1 auto")
                self.team.click("home")
                if limit == 4:
                    with self.assertRaisesRegex(control.Refused, "insufficient_budget"):
                        self.review(1)
                    self.assertFalse(any(p["released"] for p in self.phases()))
                else:
                    review = self.review(1)
                    self.assertEqual(review["scope"]["authority"]["onePass"], 6)
                    self.assertEqual(self.resolve(review), {"status": "applied"})
                    self.assertEqual([p["released"] for p in self.phases()], [True, False])
                self.untouched()

    def test_remaining_grant_and_guest_ceiling_are_independent_limits(self):
        self.install(plan(), limit=4)
        with self.assertRaisesRegex(control.Refused, "insufficient_budget"):
            self.review()
        self.untouched()
        self.install(plan(1, 32, pipeline="code"), limit=128)
        with self.assertRaisesRegex(control.Refused, "action_unavailable"):
            self.review()
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()

    def test_free_draft_never_inherits_a_standard_phase_decision(self):
        self.install(plan())
        self.team.click("phases")
        self.team.click("select", "2")
        self.team.click("phases")
        self.team.click("mode")
        self.team.click("home")
        report = attention.report(self.inputs)
        self.assertEqual([i["mode"] for i in report["rows"]], ["standard", "free"])
        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
            self.review(2)
        self.assertFalse(any(p["released"] for p in self.phases()))
        self.untouched()


if __name__ == "__main__":
    unittest.main()
