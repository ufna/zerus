"""Source queue verdicts on real sandboxed WhiteWh reports with a scripted owner."""

from contextlib import closing, contextmanager
from copy import deepcopy
import json
import os
import sqlite3
import sys
import unittest
from unittest.mock import patch


ENABLED = sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
if ENABLED:
    import attention
    import control
    import decisions
    import test_queue_plans


@unittest.skipUnless(ENABLED, "Linux source operator with Bubblewrap required")
class QueueReports(unittest.TestCase):
    def install(self, pipeline="solo", count=1):
        self.flow = test_queue_plans.QueuePlans()
        self.addCleanup(self.flow.doCleanups)
        data = test_queue_plans.plan(count, 1, pipeline)
        data["phases"].pop()
        self.team = self.flow.install(data)

    def start(self, gate="decide"):
        self.team.click("approve")
        self.assertEqual(self.flow.run_team()["gate"], gate)

    def effects(self):
        return [r["id"] for r in self.team.cli("audit")["rows"]]

    @contextmanager
    def no_dispatch(self):
        calls = self.team.calls.copy()
        audit = self.team.cli("audit")
        with patch.object(control.session_host.Host, "_run", side_effect=AssertionError) as owner:
            yield
        owner.assert_not_called()
        self.assertEqual(self.team.calls, calls)
        self.assertEqual(self.team.cli("audit"), audit)

    def queue(self):
        return attention.report(self.flow.inputs)

    def review(self, action, note=None):
        queue = self.queue()
        self.assertEqual(len(queue["rows"]), 1)
        return decisions.review(self.flow.inputs, queue["queueSha256"], 1, action, note)

    def resolve(self, proposal, *, outcome=False):
        return decisions.resolve(self.flow.operator, proposal, proposal["scopeSha256"], outcome=outcome)

    def test_accept_binds_the_visible_report_and_defers_dependent_work_until_run(self):
        self.install(count=2)
        self.start()
        self.assertEqual(self.effects(), ["start-2", "work-1-1", "verify-1-1"])
        with self.no_dispatch():
            queue = self.queue()
            self.assertNotIn("Document section", str(queue))
            self.assertNotIn("пример", str(queue))
            proposal = self.review("accept")
            scope = proposal["scope"]
            self.assertEqual(scope["item"], queue["rows"][0])
            self.assertEqual(scope["command"], {"id": "accept"})
            view, gate = scope["view"], scope["gate"]
            self.assertTrue(view["title"].endswith(" / Waiting for you"))
            self.assertIn({"id": "accept", "label": "Accept this step"}, view["actions"])
            self.assertIn({"label": "#1  Attempt 1", "value": "Document section 1"}, view["rows"])
            self.assertIn({"label": "Acceptance", "value": "Check пример 1"}, view["rows"])
            self.assertIn("End of section 1", str(view))
            self.assertNotIn("End of section 2", str(proposal))
            self.assertEqual((gate["task"], gate["attempt"], gate["author"], gate["pipeline"]), (1, 1, 2, "solo"))
            self.assertEqual(gate["stages"], ["work", "verify", "decide"])
            self.assertTrue(gate["hasVerify"])
            self.assertIn("Inspect the work and the self-check.", str(view))
            self.assertIn("Acceptance completes the task.", str(view))
            self.assertEqual([(r["id"], r["slot"], r["result"]) for r in gate["evidence"]],
                             [("work-1-1", 2, 1), ("verify-1-1", 2, 1)])
            with attention.snapshot(self.flow.checkpoint) as db:
                token = json.loads(db.execute("SELECT data FROM team").fetchone()[0])["gate"]["ticket"]
            for secret in (*self.team.secrets, token, str(self.team.root)):
                self.assertNotIn(secret, str(proposal))
            self.assertEqual(self.resolve(proposal), {"status": "applied"})
            self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
            self.assertFalse(self.queue()["rows"])
        report = self.flow.run_team()
        self.assertEqual((report["completed"], report["gate"]), (1, "decide"))
        self.assertEqual(self.effects(), ["start-2", "work-1-1", "verify-1-1", "work-2-1", "verify-2-1"])
        with self.no_dispatch():
            with self.assertRaises(control.Refused):
                self.resolve(proposal)
            self.assertEqual(self.queue()["rows"][0]["task"], 2)
            self.assertEqual(self.resolve(self.review("accept")), {"status": "applied"})
        self.assertEqual(self.flow.run_team()["status"], "done")

    def test_return_runs_one_new_attempt_and_the_second_return_holds_at_the_limit(self):
        self.install()
        self.start()
        with self.no_dispatch():
            with self.assertRaisesRegex(control.Refused, "unexpected_note"):
                self.review("return", "Unapproved instruction")
            prior = self.review("return")
            self.assertEqual(prior["scope"]["command"], {"id": "return"})
            self.assertEqual(prior["scope"]["gate"]["returnState"], "queued")
            self.assertEqual(self.resolve(prior), {"status": "applied"})
            self.assertEqual(self.resolve(prior, outcome=True), {"status": "applied"})
        report = self.flow.run_team()
        self.assertEqual((report["gate"], report["returns"]), ("decide", 1))
        self.assertEqual(self.effects(), ["start-2", "work-1-1", "verify-1-1", "work-1-2", "verify-1-2"])
        with self.no_dispatch():
            with self.assertRaises(control.Refused):
                self.resolve(prior)
            second = self.review("return")
            gate = second["scope"]["gate"]
            self.assertEqual((gate["attempt"], gate["rounds"], gate["returnState"]), (2, 2, "held"))
            self.assertEqual([r["id"] for r in gate["evidence"]], ["work-1-2", "verify-1-2"])
            for field in ("item", "gate"):
                changed = deepcopy(second)
                changed["scope"][field]["attempt"] = 1
                changed["scopeSha256"] = decisions.digest(changed["scope"])
                with self.subTest(field=field), self.assertRaises(control.Refused):
                    self.resolve(changed)
            self.assertEqual(self.resolve(second), {"status": "applied"})
            self.assertEqual(self.resolve(prior, outcome=True), {"status": "applied"})
        report = self.flow.run_team()
        self.assertEqual((report["status"], report["returns"], report["effects"]), ("blocked", 2, 5))
        self.assertEqual([row["kind"] for row in self.queue()["rows"]], ["held"])

    def test_replaced_offer_and_changed_evidence_cannot_approve(self):
        self.install()
        self.start()
        with self.no_dispatch():
            prior = self.review("accept")
            self.team.cli("view")
            self.assertEqual(self.resolve(prior), {"status": "stale"})
            proposal = self.review("accept")
            altered = deepcopy(proposal)
            altered["scope"]["gate"]["evidence"][-1]["id"] = "verify-1-2"
            altered["scopeSha256"] = decisions.digest(altered["scope"])
            with self.assertRaisesRegex(control.Refused, "different_review"):
                self.resolve(altered)
        # A local receipt changed after review. The guest page alone still looks identical.
        with closing(sqlite3.connect(self.team.operator / "operator.db")) as db, db:
            row = db.execute("UPDATE effects SET result=0 WHERE id='verify-1-1' AND result=1")
            self.assertEqual(row.rowcount, 1)
        with self.no_dispatch():
            with self.assertRaises(control.Refused):
                self.resolve(proposal)
            self.assertEqual(self.queue()["rows"][0]["kind"], "decide")

    def test_board_return_action_is_never_a_report_verdict(self):
        self.install()
        self.start()
        with self.no_dispatch():
            for action in ("workflow", "board", "dependencies"):
                self.team.click(action)
            board = self.team.cli("view")["view"]
            self.assertIn({"id": "return", "label": "Back to board"}, board["actions"])
            with self.assertRaisesRegex(control.Refused, "return_to_plan"):
                self.review("return")
            self.assertEqual(self.team.cli("view")["view"], board)
            self.assertEqual(self.queue()["rows"][0]["kind"], "decide")

    def test_interrupted_return_is_settled_from_the_original_decision_only(self):
        self.install()
        self.start()
        display = control.session_views._Display
        invoke = display.invoke

        def lose_reply(owner, generation, method, event):
            answer = invoke(owner, generation, method, event)
            if method == "command" and event["id"] == "return":
                raise RuntimeError("interrupted after guest commit")
            return answer

        with self.no_dispatch():
            proposal = self.review("return")
            with patch.object(display, "invoke", lose_reply):
                self.assertEqual(self.resolve(proposal), {"status": "unknown"})
            with self.assertRaises(control.Refused):
                self.resolve(proposal)
            for _ in range(2):
                self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
            altered = deepcopy(proposal)
            altered["scope"]["gate"]["attempt"] = 2
            altered["scopeSha256"] = decisions.digest(altered["scope"])
            with self.assertRaises(control.Refused):
                self.resolve(altered, outcome=True)
        report = self.flow.run_team()
        self.assertEqual((report["returns"], report["effects"]), (1, 5))
        self.assertEqual(self.queue()["rows"][0]["attempt"], 2)

    def test_accepting_a_custom_decision_does_not_skip_the_next_review(self):
        self.install()
        for action in ("designer", "catalog", "builder"):
            self.team.click(action)
        self.team.click("append-gate", "decide")
        self.team.click("append-review")
        self.team.click("save", "check-first")
        self.team.click("home")
        self.team.click("open", "1")
        self.team.click("pipeline", "check-first")
        self.team.click("home")
        self.start()
        with self.no_dispatch():
            proposal = self.review("accept")
            gate = proposal["scope"]["gate"]
            self.assertFalse(gate["hasVerify"])
            self.assertIn("No self-check precedes this decision.", str(proposal["scope"]["view"]))
            self.assertIn("Next step on acceptance is Review.", str(proposal["scope"]["view"]))
            self.assertEqual(gate["nextStage"], "review")
            self.assertEqual([r["id"] for r in gate["evidence"]], ["work-1-1"])
            self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual(self.flow.run_team()["status"], "done")
        self.assertEqual(self.effects(), ["start-2", "work-1-1", "start-4", "review-1-1"])

    def test_manual_and_measured_build_gates_remain_untouched(self):
        for pipeline, gate in (("desktop", "owner"), ("release", "build")):
            with self.subTest(pipeline=pipeline):
                self.install(pipeline)
                self.start(gate)
                before = self.flow.checkpoint.read_bytes()
                with self.no_dispatch():
                    for action in ("accept", "return", "pass", "fail"):
                        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
                            self.review(action)
                    self.assertEqual(self.queue()["rows"][0]["kind"], gate)
                self.assertEqual(self.flow.checkpoint.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
