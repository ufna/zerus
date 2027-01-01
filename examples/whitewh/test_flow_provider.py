"""Run the assembled program with isolated state and a recording session port."""

import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import uuid

import flow_program


PAGE = dict(surface="page", selection=None,
            features=["input.document/1", "input.choices/1", "input.edit/1"])


def workflow(reviewer=None):
    owner = {"type": "role", "role": reviewer} if reviewer else {"type": "person"}
    return dict(schema=1, revision=2, nodes=[
        dict(id="start", kind=dict(type="start")),
        dict(id="do", kind=dict(type="agent", role="writer", outcomes=["done", "stuck"])),
        dict(id="check", kind=dict(type="review", reviewer=owner, outcomes=["yes", "again"])),
        dict(id="finish", kind=dict(type="finish")),
    ], edges=[{"from": a, "outcome": b, "to": c} for a, b, c in (
        ("start", "next", "do"), ("do", "done", "check"), ("do", "stuck", "finish"),
        ("check", "again", "do"), ("check", "yes", "finish"),
    )])


class Workflow(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "data"
        self.effects = []
        self.answers = {}
        self.open()

    def open(self, slots=1):
        self.targets = [f"{i:032x}" for i in range(1, slots + 1)]
        namespace = {}
        exec(compile(flow_program.build(slots), "<workflow>", "exec"), namespace)
        self.app = SimpleNamespace(**namespace)

    def call(self, body):
        if body["op"] == "targets":
            return {"targets": self.targets}
        if body["op"] == "receipt":
            return self.answers.get(body["request"]["id"], {"status": "absent"})
        self.assertNotIn(body["id"], [e["id"] for e in self.effects])
        self.effects.append(body)
        if body["op"] == "start":
            reply = dict(status="confirmed", session=uuid.uuid4().hex)
        else:
            reply = dict(status="unknown")
        self.answers[body["id"]] = reply
        return reply

    def tick(self):
        return self.app.native_step(self.path, self.call)

    def page(self):
        data = self.app.view(self.path, PAGE)
        self.assertLessEqual(len(data["actions"]), 8)
        self.assertLessEqual(len(data["rows"]), 12)
        return data

    def status(self):
        return self.page()["rows"][0]["value"]

    def click(self, key, value=None, *, status="applied", **kw):
        event = dict(PAGE, request=uuid.uuid4().hex, revision=self.page()["revision"], id=key, **kw)
        if value is not None:
            event["value"] = value
        self.assertEqual(self.app.command(self.path, event), {"status": status}, key)
        return event

    def install(self, graph=None):
        self.click("import", document=json.dumps(graph or workflow()))

    def begin(self, graph=None):
        self.install(graph)
        self.click("enable")
        self.click("run", "Try one example.")

    def deliver(self, code, text=None):
        self.answers[self.effects[-1]["id"]] = {"status": "confirmed", "result": code}
        if text is not None:
            self.answers[self.effects[-1]["id"]]["resultText"] = text
        self.tick()

    def test_preview_does_not_issue_or_enable(self):
        self.install()
        self.click("preview")
        self.click("data", '{"lines":3}')
        self.click("decide", "done")
        self.click("decide", "again")
        self.assertTrue(self.tick()["idle"])
        self.click("decide", "done")
        self.click("decide", "yes")
        self.assertEqual(self.status(), "Finished")
        self.click("run", "no", status="refused")
        self.assertFalse(self.effects)
        self.click("history")
        self.assertIn("lines", json.dumps(self.page()))

    def test_person_return_reuses_one_slot_with_distinct_send(self):
        self.begin()
        self.tick()
        self.tick()
        self.open()
        self.deliver(1, '{"count":5}')
        self.assertIn("count", json.dumps(self.page()))
        self.assertEqual(self.status(), "Waiting for you")
        self.click("data", '{"note":"another sample"}')
        self.click("decide", "again")
        self.tick()
        self.assertIn("another sample", self.effects[-1]["text"])
        self.assertEqual(len(self.effects), 3)
        self.assertEqual(self.effects[1]["session"], self.effects[2]["session"])
        self.deliver(1)
        self.click("decide", "yes")
        self.assertEqual(self.status(), "Finished")
        self.assertTrue(self.tick()["idle"])

    def test_pause_fences_after_a_lost_reply_and_reopen(self):
        self.begin(workflow())
        self.tick()
        self.tick()
        self.click("pause")
        self.open()
        self.tick()
        self.assertEqual(self.status(), "Finishing current step")
        self.click("end", status="refused")
        self.click("run", "retry", status="refused")
        self.deliver(1)
        self.assertEqual(self.status(), "Paused")
        self.click("decide", "again", status="refused")
        self.click("resume")
        self.click("decide", "yes")
        self.assertEqual(len(self.effects), 2)

    def test_numeric_only_reviewer_can_see_request_and_choice(self):
        self.begin()
        self.tick()
        self.tick()
        self.deliver(1)
        body = json.dumps(self.page())
        for field in ("No result data supplied", "Try one example.", "done", "Visit 1"):
            self.assertIn(field, body)
        self.click("request")
        self.assertIn("Try one example.", json.dumps(self.page()))
        self.click("home")
        self.click("decide", "yes")

    def test_run_identity_and_no_credit_for_an_unexpected_prior_receipt(self):
        self.begin()
        self.tick()
        self.tick()
        ids = [e["id"] for e in self.effects]
        self.assertEqual(ids[0].split("-")[1], ids[1].split("-")[1])
        self.path.unlink()
        self.app._marker(self.path).unlink()
        self.begin()
        self.tick()
        self.assertNotEqual(ids[0], self.effects[-1]["id"])
        def duplicate(request):
            self.assertEqual(request["op"], "receipt")
            return dict(status="confirmed", result=1)
        self.app.native_step(self.path, duplicate)
        self.assertTrue(self.tick()["idle"])
        self.assertEqual(self.status(), "Needs attention")
        self.click("end")
        self.click("enable", status="refused")

    def test_role_review_requires_a_different_slot(self):
        self.install(workflow("reviewer"))
        self.click("enable", status="refused")
        self.assertFalse(self.effects)

    def test_bindings_and_tab_follow_confirmed_slots(self):
        self.open(2)
        self.install(workflow("reviewer"))
        self.click("roles")
        self.click("assign", "1-1")
        self.click("home")
        self.click("enable", status="refused")
        self.click("roles")
        self.click("assign", "1-2")
        self.click("home")
        self.click("enable")
        self.click("run", "Review")
        self.tick()
        self.tick()
        self.deliver(1, '{"example":42}')
        self.tick()
        self.tick()
        self.assertIn("example", self.effects[-1]["text"])
        self.deliver(1)
        report = self.app.groups(self.path, {})
        self.assertEqual(report["memberTabs"], 1)
        self.assertEqual(len(report["groups"][0]["members"]), 2)
        self.assertEqual(self.status(), "Finished")

    def test_unknown_and_missing_receipt_never_replay(self):
        self.begin()
        self.tick()
        self.tick()
        self.tick()
        self.answers.clear()
        self.tick()
        self.open()
        self.tick()
        self.assertEqual(len(self.effects), 2)
        self.assertEqual(self.status(), "Needs attention")
        self.click("end", status="refused")
        self.click("decide", "yes", status="refused")

    def test_crash_before_first_dispatch_reads_only(self):
        self.begin()
        def lost(request):
            if request["op"] == "start":
                raise TimeoutError
            return self.call(request)
        with self.assertRaises(TimeoutError):
            self.app.native_step(self.path, lost)
        self.open()
        self.tick()
        self.assertEqual(self.status(), "Needs attention")
        self.assertFalse(self.effects)

    def test_lost_start_after_admission_recovers_from_receipt(self):
        self.begin()
        def lost(request):
            status = self.call(request)
            if request["op"] == "start":
                raise TimeoutError
            return status
        with self.assertRaises(TimeoutError):
            self.app.native_step(self.path, lost)
        self.open()
        self.tick()
        self.tick()
        self.assertEqual([x["op"] for x in self.effects], ["start", "send"])

    def test_zero_and_non_json_cannot_invent_an_outcome(self):
        self.begin()
        self.tick()
        self.tick()
        self.deliver(0)
        self.assertEqual(self.status(), "Needs attention")
        self.click("end")
        self.click("enable")
        self.click("run", "New")
        self.tick()
        self.deliver(1, "{")
        self.assertEqual(self.status(), "Needs attention")
        self.click("end")
        self.assertTrue(self.tick()["idle"])

    def test_edit_lost_response_stale_and_partial_loss(self):
        self.install()
        event = self.click("enable")
        self.open()
        self.assertEqual(self.app.outcome(self.path, event), {"status": "applied"})
        self.assertEqual(self.app.command(self.path, event), {"status": "applied"})
        self.assertEqual(self.app.command(self.path, dict(event, id="disable")), {"status": "refused"})
        new = dict(event, request=uuid.uuid4().hex)
        self.assertEqual(self.app.outcome(self.path, new), {"status": "absent"})
        self.assertEqual(self.app.command(self.path, new), {"status": "stale"})
        self.path.unlink()
        self.assertEqual(self.app.outcome(self.path, event), {"status": "unknown"})
        with self.assertRaises(ValueError):
            self.tick()

    def test_manual_measurement_and_preview_use_same_numeric_rule(self):
        graph = workflow()
        graph["nodes"][1]["kind"] = dict(type="command", command="local measure", outcomes=["ok"])
        graph["nodes"].append(dict(id="compare", kind=dict(
            type="decision", otherwise="pass", rules=[dict(outcome="inspect", when=[
                dict(input="do", field="errors", op=">", value=0)])])))
        graph["edges"][1:3] = [{"from": a, "outcome": b, "to": c} for a, b, c in (
            ("do", "ok", "compare"), ("compare", "pass", "finish"), ("compare", "inspect", "check"))]
        self.install(graph)
        for live in (False, True):
            if live:
                self.click("enable")
                self.click("run", "Check")
            else:
                self.click("preview")
            self.click("data", '{"errors":1}')
            self.click("decide", "ok")
            self.click("decide", "again")
            self.click("data", '{"errors":0}')
            self.click("decide", "ok")
            self.assertEqual(self.status(), "Finished")
        self.assertFalse(self.effects)
        self.click("history")
        self.click("next")
        self.click("back")
        self.click("home")

    def test_bounds_and_edit_rejections(self):
        for slots in (0, 9, True):
            with self.assertRaises(ValueError):
                flow_program.build(slots)
        for text in ('{"schema":1,"schema":1}', '{"v":NaN}', '[', '{"schema":true}', " " * 65537):
            self.click("import", document=text, status="refused")
        graph = workflow()
        graph["nodes"][1]["kind"]["instructions"] = "界" * 383
        self.begin(graph)
        self.click("import", document=json.dumps(workflow()), status="refused")
        self.tick()
        self.assertEqual(self.status(), "Needs attention")
        self.assertFalse(self.effects)
        self.click("inspect")
        self.click("next")
        self.assertIn("Instruction", json.dumps(self.page()))
