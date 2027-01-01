"""One owner answer through the source operator, real sandbox and scripted sessions."""

from contextlib import closing
import json
import os
import sys
import unittest
from unittest.mock import patch


ENABLED = sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
if ENABLED:
    import control
    import test_findings_flow


QUESTION = 'Should the title use "Пример" or another word?'
ANSWER = 'Use the approved heading "Обзор" for this section.'
WORK, REVIEW = "work-1-1", "review-1-1"


@unittest.skipUnless(ENABLED, "Linux source operator with Bubblewrap required")
class QuestionsFlow(unittest.TestCase):
    def install(self, *, findings=True, asker=2, question=QUESTION):
        case = self.case = test_findings_flow.FindingsFlow()
        self.addCleanup(case.doCleanups)
        self.asker, self.question = asker, question
        self.original = case.owner
        self.wires, self.results, self.receipts = {}, {}, []

        case.owner = self.owner
        case.install(findings=findings)
        self.team = case.team
        self.click, self.cli, self.drive = case.team.click, case.team.cli, case.drive

    def owner(self, argv, stdin):
        case = self.case
        if argv[1:4] == ["extension", "provider", "send"]:
            # The resumed stage has the same human label as its first send.
            # Retain the original fixture's identity checks and key by request.
            reply = case.original(argv, stdin)
            data = json.loads(stdin)
            request = data["request"]
            self.wires[request] = json.loads(data["wire"])["text"]
            slot, _ = case.flow.sent[request]
            result = dict(status="confirmed", active=True, value=1)
            if slot == self.asker and not any(r["value"] == 6 for r in self.results.values()):
                result["value"] = 6
                if self.question is not None:
                    result["text"] = self.question
            self.results[request] = result
            return reply
        if argv[1:4] == ["extension", "provider", "receipt"]:
            request = json.loads(stdin)["request"]
            if request not in self.results:
                # The host must fence a changed session before registering a ticket.
                self.assertNotIn(request, case.flow.tickets)
                return control.encode(dict(status="absent", active=True))
            self.receipts.append(request)
            return control.encode(self.results[request])
        return self.original(argv, stdin)

    def arm(self):
        self.click("open", "1")
        self.click("defer", "owner")
        self.assertNotIn("assign", self.actions())
        self.click("home")

    def actions(self):
        return {action["id"] for action in self.cli("view")["view"]["actions"]}

    def through_work(self):
        for _ in range(10):
            self.drive(1)
            if self.wires:
                break
        self.assertEqual(len(self.wires), 1)
        self.assertEqual(self.cli("audit")["rows"][-1]["id"], WORK)

    def notices(self):
        with closing(control.session_host.Host(self.team.operator, cli="/usr/bin/false")) as host:
            request = control.session_views.SessionViews([host]).request
            query = dict(op="groups", provider=control.PAGE["provider"])
            legacy = request(query)
            current = request(dict(query, notices="1"))
        notices = current.pop("notices")
        self.assertEqual(current, legacy)
        for secret in ["Пример", "Обзор", *self.team.secrets]:
            self.assertNotIn(secret, str(notices))
        return notices

    def open_question(self):
        report = self.drive()
        self.assertEqual((report["status"], report["parked"]), ("parked", [1]))
        self.assertNotIn("Пример", str(report))
        self.assertTrue(any("question" in text.lower() and "#1" in text for text in self.notices()))
        self.click("open", "1")
        self.assertTrue({"unpark", "assign", "retry", "defer"}.isdisjoint(self.actions()))
        self.cli("command", "--id", "unpark", "--offer", self.team.offer(), fail=True)
        self.click("question")
        view = self.cli("view")["view"]
        self.assertIn(QUESTION, " ".join(row["value"] for row in view["rows"]))
        self.assertTrue({"answer", "decline"} <= self.actions())

    def deliveries(self, expected, answered=None):
        # Compare host history, guest submissions, registered permissions and
        # actual wires independently, including sends to unrelated members.
        rows = [r for r in self.cli("audit")["rows"] if r["op"] == "send"]
        guest = [q for q, _ in self.case.guest if q["op"] == "send"]
        self.assertEqual([q["id"] for q in guest], [key for key, _, _ in expected])
        self.assertEqual([r["id"] for r in rows], [q["id"] for q in guest])
        self.assertEqual([r["request"] for r in rows], list(self.wires))
        self.assertEqual(list(self.case.expected), list(self.wires))
        self.assertEqual(self.receipts, list(self.wires))
        by_id = {}
        for row, query, (key, slot, limit) in zip(rows, guest, expected):
            request = row["request"]
            self.assertEqual(self.case.flow.sent[request][0], slot)
            if limit is None:
                self.assertNotIn("resultTextBytes", query)
                self.assertNotIn("result_text_bytes", self.case.expected[request])
            else:
                self.assertEqual(query["resultTextBytes"], limit)
                self.assertEqual(self.case.expected[request]["result_text_bytes"], limit)
            self.assertEqual(row["result"], self.results[request]["value"])
            if key.endswith("-resume"):
                self.assertEqual(query["session"], by_id[key.removesuffix("-resume")]["session"])
            by_id[key] = query
            text = self.wires[request]
            if key == answered:
                self.assertIn(json.dumps(ANSWER, ensure_ascii=False), text)
                self.assertNotIn("6 with text", text)
            else:
                self.assertNotIn("Обзор", text)
                self.assertNotIn("Пример", text)
            for secret in self.team.secrets:
                if secret != self.case.flow.tickets[request]:
                    self.assertNotIn(secret, text)
        for audit in (self.cli("audit"), self.cli("audit", "--decisions")):
            self.assertNotIn("Пример", str(audit))
            self.assertNotIn("Обзор", str(audit))

    def test_interrupted_worker_question_and_answer_resume_once_with_other_work_queued(self):
        self.install()
        self.arm()
        self.click("phases")
        self.click("extend", "Follow-up")
        self.click("add", "[1] Write the index")
        self.click("approve")
        self.through_work()
        # The owner result reached the durable operator journal before the guest poll.
        lost = test_findings_flow.Interrupted
        with patch.object(control.OperatorHost, "step", side_effect=lost), self.assertRaises(lost):
            self.drive(1)
        self.assertEqual(self.cli("audit")["rows"][-1]["result"], 6)
        self.open_question()
        retired, current = self.team.offer(), self.team.offer()
        self.assertEqual(self.cli("command", "--offer", retired, "--id", "decline"), {"status": "stale"})
        args = ("--offer", current, "--id", "answer", "--value", ANSWER)
        # Lose the host's reply after the guest committed this specific answer.
        with patch.object(control.session_views.views.Views, "_finish", side_effect=OSError):
            self.cli("command", *args, fail=True)
        self.assertEqual(self.cli("view")["unresolved"], current)
        self.assertEqual(self.cli("run", fail=True), {"error": "unresolved_input"})
        for _ in range(2):
            self.assertEqual(self.cli("outcome", "--offer", current), {"status": "applied"})
            self.assertEqual(self.cli("command", *args), {"status": "stale"})
        self.assertEqual(len(self.wires), 1)
        self.assertFalse(any("question" in text.lower() for text in self.notices()))
        report = self.drive()
        self.assertEqual((report["status"], report["completed"], report["returns"]), ("done", 2, 0))
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.notices(), [])
        self.deliveries([(WORK, 2, 384), (WORK + "-resume", 2, None), (REVIEW, 4, 384),
                         ("work-2-1", 3, None), ("review-2-1", 4, 384)], WORK + "-resume")

    def test_review_answer_waits_for_resume_and_returns_only_to_the_reviewer(self):
        self.install(asker=4)
        self.through_work()
        self.click("pause")
        self.assertEqual(self.drive()["status"], "paused")
        self.arm()
        self.click("resume")
        self.open_question()
        for invalid in ("multi\nline", "x" * 97):
            self.cli("command", "--id", "answer", "--offer", self.team.offer(), "--value", invalid, fail=True)
        self.click("answer", ANSWER)
        self.click("home")
        self.click("pause")
        self.assertEqual(self.drive()["status"], "paused")
        self.assertEqual(len(self.wires), 2)
        self.click("resume")
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(self.case.flow.starts, [2, 4])
        self.deliveries([(WORK, 2, None), (REVIEW, 4, 384), (REVIEW + "-resume", 4, 384)], REVIEW + "-resume")

    def test_replaced_worker_run_cannot_receive_an_already_queued_answer(self):
        self.install()
        self.arm()
        self.open_question()
        self.click("answer", ANSWER)
        self.assertTrue({"assign", "move", "defer", "question"}.isdisjoint(self.actions()))
        origins = self.team.origins
        origins["codex/fixture/member2"]["run_id"] = origins["codex/fixture/member3"]["run_id"]
        report = self.drive()
        self.assertEqual((report["status"], report["held"]), ("blocked", [1]))
        row = self.cli("audit")["rows"][-1]
        self.assertEqual((row["id"], row["state"]), (WORK + "-resume", "refused"))
        self.assertEqual(self.case.flow.starts, [2])
        self.assertEqual(len(self.wires), 1)
        self.assertEqual(list(self.case.flow.tickets), list(self.wires))

    def test_decline_holds_and_a_late_answer_cannot_send_anything(self):
        self.install()
        self.arm()
        self.open_question()
        offer = self.click("decline")
        self.assertEqual(self.cli("command", "--offer", offer, "--id", "answer", "--value", ANSWER),
                         {"status": "stale"})
        report = self.drive()
        self.assertEqual((report["status"], report["held"]), ("blocked", [1]))
        self.assertEqual(self.cli("outcome", "--offer", offer), {"status": "applied"})
        self.notices()
        self.deliveries([(WORK, 2, 384)])

    def test_numeric_only_program_cannot_grant_question_text(self):
        self.install(findings=False, question=None)
        self.click("open", "1")
        self.assertEqual(self.cli("command", "--offer", self.team.offer(), "--id", "defer", "--value", "owner"),
                         {"status": "refused"})
        self.assertEqual(self.drive()["status"], "blocked")
        self.assertNotIn("question", self.actions())
        self.deliveries([(WORK, 2, None)])

    def test_armed_member_without_question_text_cannot_request_an_answer(self):
        self.install(question=None)
        self.arm()
        self.assertEqual(self.drive()["status"], "blocked")
        self.click("open", "1")
        self.assertNotIn("question", self.actions())
        self.deliveries([(WORK, 2, 384)])

    def test_disarming_revokes_work_text_and_code_six_cannot_reopen_a_question(self):
        self.install(question=None)
        self.click("open", "1")
        self.click("defer", "owner")
        self.click("disarm")
        self.assertEqual(self.drive()["status"], "blocked")
        self.assertNotIn("question", self.actions())
        self.deliveries([(WORK, 2, None)])


if __name__ == "__main__":
    unittest.main()
