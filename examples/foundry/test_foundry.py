"""Contract tests with a delayed, in-memory session/1 operator."""

import importlib.util
import json
import re
import runpy
import sys
import tempfile
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import foundry


PAGE = {"surface": "page", "selection": None}
TARGETS = ["1" * 32, "2" * 32]


def answer(text):
    if "6 trays of 4" in text:
        return 24
    if "Check " in text:
        x, y, z = map(int, re.search(r"Check (\d+) \+ (\d+) = (\d+)", text).groups())
        return int(x + y == z)
    problem = re.search(r"Calculate (?:only )?(\d+(?: \+ \d+)+)", text).group(1)
    return sum(map(int, problem.split(" + ")))


class Operator:
    def __init__(self, targets=None):
        self.targets = TARGETS if targets is None else targets
        self.requests = {}
        self.receipts = {}
        self.started = []
        self.calls = []
        self.reads = []
        self.pages = []
        self.crash = None

    def __call__(self, request):
        self.calls.append(request["op"])
        if request["op"] == "targets":
            return {"targets": self.targets}
        if request["op"] in ("events", "snapshot"):
            self.reads.append(request)
            return self.pages.pop(0) if self.pages else {"status": "refused", "reason": "permission"}
        if request["op"] == "receipt":
            body = request["request"]
            if body["id"] not in self.requests:
                return {"status": "absent"}
            assert self.requests[body["id"]] == body
            return self.receipts[body["id"]]

        key = request["id"]
        assert key not in self.requests and re.fullmatch("[a-z0-9.-]{1,64}", key)
        self.requests[key] = json.loads(json.dumps(request))
        if request["op"] == "start":
            self.started.append(request["target"])
            receipt = {"status": "confirmed", "session": f"{len(self.started):032x}"}
        else:
            assert request["op"] == "send" and len(request["text"].encode()) <= 256
            assert request["session"] in [r.get("session") for r in self.receipts.values()]
            receipt = {"status": "confirmed", "result": answer(request["text"])}
        self.receipts[key] = receipt
        if key == self.crash:
            raise ConnectionError("Lost response")
        # A delivery receipt never includes the worker result on the first step.
        return {"status": "unknown" if request["op"] == "start" else "confirmed"}


class FoundryTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "batch.sqlite"
        self.port = Operator()

    def step(self):
        self.port.calls.clear()
        report = foundry.native_step(self.path, self.port)
        self.assertLessEqual(len(self.port.calls), 4)
        self.assertLessEqual(sum(op in ("send", "start") for op in self.port.calls), 1)
        return report

    def until(self, status):
        for _ in range(150):
            report = self.step()
            if report["status"] == status:
                return report
        self.fail(f"Did not reach {status}. Last report was {report}")

    def event(self, action, surface=PAGE, **changes):
        return dict(surface, id=action, request=uuid.uuid4().hex,
                    revision=foundry.view(self.path, surface)["revision"]) | changes

    def test_lost_reply_and_database_are_not_an_absent_decision(self):
        edit = self.begin()
        self.path.unlink()
        self.assertEqual(foundry.outcome(self.path, edit), {"status": "unknown"})
        with self.assertRaisesRegex(ValueError, "Missing provider database"):
            foundry.view(self.path, PAGE)
        self.assertEqual(foundry.outcome(self.path, edit), {"status": "unknown"})
        self.assertFalse(self.path.exists())

    def begin(self):
        edit = self.event("edit", value="1 7")
        self.assertEqual(foundry.command(self.path, edit), {"status": "applied"})
        self.assertEqual(foundry.command(self.path, self.event("begin")), {"status": "applied"})
        return edit

    def test_groups_read_only_confirmed_starts_without_initializing_storage(self):
        self.assertEqual(foundry.API["groups"], 1)
        self.assertEqual(foundry.groups(self.path, {}), {"groups": []})
        self.assertEqual(list(self.path.parent.iterdir()), [])
        self.begin()
        self.assertEqual(self.step()["pending"], "start-1")
        self.assertEqual(foundry.groups(self.path, {}), {"groups": []})
        self.assertIsNone(self.step()["pending"])
        before = self.path.read_bytes()
        self.assertEqual(foundry.groups(self.path, {}), {"memberTabs": 1, "groups": [{
            "id": "main", "label": "Foundry batch",
            "members": [{"handle": f"{1:032x}", "label": "Lead", "primary": True}],
        }]})
        self.assertEqual(self.path.read_bytes(), before)

    def member(self, role):
        crew, = foundry.groups(self.path, {})["groups"]
        member, = [item for item in crew["members"] if item["label"] == role]
        return {"surface": "tab", "selection": uuid.uuid4().hex, "member": member["handle"]}

    def start_crew(self):
        self.begin()
        for _ in range(10):
            if self.step()["pending"] == "seed":
                return
        self.fail("Crew did not start")

    def test_member_edit_changes_execution_and_review_across_replacement(self):
        self.start_crew()
        lead, worker, original, reviewer = map(self.member, ("Lead", "Worker A", "Worker B", "Reviewer"))
        first = foundry.view(self.path, worker)
        self.assertEqual(first["title"], "Foundry / Worker A")
        self.assertEqual([r["label"] for r in first["rows"]][1:], ["Job 1", "Job 3", "Job 5", "Job 7"])
        self.assertEqual(first["rows"][2]["value"], "+3  Queued")
        self.assertEqual(foundry.view(self.path, original)["rows"][1]["label"], "Job 2")
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Verify 171 pieces")
        self.assertEqual(foundry.view(self.path, reviewer)["actions"], [])
        self.assertNotIn(worker["member"], json.dumps(first))
        change = first["actions"][0]
        self.assertEqual(change["id"], "add-3." + worker["selection"])
        edit = self.event(change["id"], worker, value="8")
        self.assertEqual(foundry.command(self.path, edit), {"status": "applied"})
        self.assertEqual(foundry.command(self.path, edit), {"status": "applied"})
        self.assertEqual(foundry.outcome(self.path, edit), {"status": "applied"})
        self.assertEqual(foundry.command(self.path, dict(edit, member=original["member"]))["status"], "refused")
        self.assertEqual(foundry.command(self.path, dict(edit, request=uuid.uuid4().hex))["status"], "stale")
        self.assertEqual(foundry.view(self.path, worker)["rows"][2]["value"], "+8  Queued")
        self.assertEqual(foundry.view(self.path, reviewer)["rows"][3]["value"], "+8  Worker A  Queued")
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Verify 176 pieces")
        self.assertIn("+8", foundry.view(self.path, PAGE)["rows"][4]["value"])

        gate = self.until("build")
        self.assertIn("Calculate 33 + 8.", self.port.requests["make-3-1"]["text"])
        self.assertIn("Check 33 + 8 = 41.", self.port.requests["review-3-1"]["text"])
        self.assertEqual(foundry.view(self.path, worker)["actions"], [])
        foundry.notify(self.path, {"request": uuid.uuid4().hex, "value": gate["ticket"] + " " + "e" * 64})
        self.assertEqual(self.step()["pending"], "start-worker-c")
        self.assertIsNone(self.step()["pending"])
        self.assertEqual(self.step()["pending"], "make-16-1")
        replacement = self.member("Worker C")
        self.assertEqual(foundry.view(self.path, original)["rows"], [])
        next_edit = self.event("add-18." + replacement["selection"], replacement, value="4")
        self.assertEqual(foundry.command(self.path, dict(next_edit, member=original["member"],
                                                       request=uuid.uuid4().hex))["status"], "refused")
        self.assertEqual(foundry.command(self.path, next_edit)["status"], "applied")
        self.assertEqual(foundry.view(self.path, replacement)["rows"][1]["value"], "+7  Current")
        self.assertEqual(foundry.view(self.path, replacement)["rows"][2]["value"], "+4  Queued")
        done = self.until("done")
        self.assertEqual((done["total"], done["returns"], done["effects"]), (171, 1, 69))
        self.assertIn(" + 4.", self.port.requests["make-18-1"]["text"])
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Confirmed 171 pieces")
        self.assertEqual(foundry.view(self.path, replacement)["actions"], [])

    def test_member_commands_only_edit_offered_future_jobs(self):
        self.start_crew()
        worker = self.member("Worker A")
        selection = worker["selection"]
        ordinary = {"surface": "tab", "selection": selection}
        original = foundry.view(self.path, worker)
        action = "add-3." + selection
        for role in ("Lead", "Reviewer", "Worker B"):
            context = dict(self.member(role), selection=selection)
            self.assertEqual(foundry.command(self.path, self.event(action, context, value="8"))["status"], "refused")
        for context in (ordinary, PAGE, dict(worker, surface="page", selection=None),
                        dict(worker, member="f" * 32), dict(worker, member=None),
                        dict(worker, selection=uuid.uuid4().hex), dict(worker, selection="bad")):
            with self.subTest(context=context):
                self.assertEqual(foundry.command(self.path, self.event(action, context, value="8"))["status"], "refused")
        for bad in ("edit", "begin", "next." + selection, "add-1." + selection,
                    "add-2." + selection, "add-9." + selection):
            self.assertEqual(foundry.command(self.path, self.event(bad, worker, value="8"))["status"], "refused")
        for value in (None, 8, "", " ", "0", "3", "10", "3 8", "٨", "8\n"):
            self.assertEqual(foundry.command(self.path, self.event(action, worker, value=value))["status"], "refused")
        self.assertEqual(foundry.view(self.path, worker), original)

        # A queued addition becomes immutable before its first submission and
        # stays so while waiting for the result, under review and after approval.
        early = self.event(action, worker, value="8")
        for _ in range(20):
            if self.step()["pending"] == "make-3-1":
                break
        self.assertIn("make-3-1", self.port.requests)
        self.assertEqual(foundry.command(self.path, early)["status"], "stale")
        self.assertEqual(foundry.command(self.path, self.event(action, worker, value="8"))["status"], "refused")
        for pending in (None, "review-3-1", None):
            self.assertEqual(self.step()["pending"], pending)
            self.assertEqual(foundry.command(self.path, self.event(action, worker, value="8"))["status"], "refused")
        self.assertEqual(self.port.receipts["review-3-1"]["result"], 1)

    def test_returned_job_stays_locked_during_correction(self):
        self.begin()
        gate = self.until("build")
        foundry.notify(self.path, {"request": uuid.uuid4().hex, "value": gate["ticket"] + " " + "e" * 64})
        for _ in range(25):
            if self.step()["pending"] == "review-20-1":
                break
        self.assertEqual(self.step()["returns"], 1)
        worker = self.member("Worker C")
        action = "add-20." + worker["selection"]
        self.assertIn("Returned", foundry.view(self.path, worker)["rows"][1]["value"])
        self.assertEqual(foundry.command(self.path, self.event(action, worker, value="7"))["status"], "refused")
        self.assertEqual(self.step()["pending"], "make-20-2")
        self.assertEqual(foundry.command(self.path, self.event(action, worker, value="7"))["status"], "refused")

    def test_edit_page_binding_and_recovery(self):
        self.assertEqual(self.step()["status"], "draft")
        self.assertEqual(self.port.calls, [])
        denied = self.event("begin")
        self.assertEqual(foundry.command(self.path, denied)["status"], "refused")
        self.assertEqual(foundry.outcome(self.path, {"request": denied["request"]})["status"], "refused")
        stale = self.event("edit", value="1 9")
        applied = self.begin()
        self.assertEqual(foundry.command(self.path, stale)["status"], "stale")
        self.assertEqual(foundry.command(self.path, applied)["status"], "applied")
        self.assertEqual(foundry.command(self.path, dict(applied, value="2 8"))["status"], "refused")
        self.assertIn("+7", foundry.view(self.path, PAGE)["rows"][1]["value"])
        self.assertEqual(foundry.command(self.path, self.event("edit", value="1 9"))["status"], "refused")
        tab = {"surface": "tab", "selection": "a" * 32}
        next_id = foundry.view(self.path, tab)["actions"][0]["id"]
        swapped = self.event(next_id, tab, selection="b" * 32)
        self.assertEqual(foundry.command(self.path, swapped)["status"], "refused")
        self.assertEqual(foundry.command(self.path, self.event(next_id, tab))["status"], "applied")
        self.assertEqual(foundry.view(self.path, PAGE)["graph"][0]["id"], "job-11")
        self.assertEqual(foundry.command(self.path, self.event("next"))["status"], "applied")
        page = foundry.view(self.path, PAGE)
        self.assertEqual(page["graph"][-1], {"id": "job-30", "label": "Job 30", "after": ["job-29"]})
        self.assertEqual([a["id"] for a in page["actions"]], ["prev"])

    def test_individual_desktop_targets_are_distinct_and_used_once(self):
        self.port = Operator([f"{i:032x}" for i in range(1, 6)])
        self.begin()
        gate = self.until("build")
        self.assertEqual(self.port.started, self.port.targets[:4])
        notice = {"request": uuid.uuid4().hex, "value": gate["ticket"] + " " + "f" * 64}
        self.assertEqual(foundry.notify(self.path, notice)["status"], "applied")
        self.assertEqual(self.until("done")["total"], 171)
        self.assertEqual(self.port.started, self.port.targets)

    def test_repeated_desktop_target_blocks_before_launch(self):
        self.port = Operator([f"{i:032x}" for i in (1, 2, 3, 4, 2)])
        self.begin()
        self.assertEqual(self.step()["status"], "blocked")
        self.assertEqual(self.port.calls, ["targets"])

    def test_complete_run_with_operator_build_gate(self):
        self.begin()
        gate = self.until("build")
        self.assertEqual((gate["completed"], gate["effects"]), (15, 35))
        self.assertEqual(self.step(), gate)
        self.assertEqual(self.port.calls, [])
        self.assertEqual(self.port.started, [TARGETS[0]] * 2 + [TARGETS[1]] * 2)
        notice = {"request": uuid.uuid4().hex, "value": gate["ticket"] + " " + "f" * 64}
        spoof = self.event("verify", value=notice["value"])
        self.assertEqual(foundry.command(self.path, spoof)["status"], "refused")
        old = dict(notice, request=uuid.uuid4().hex, value="0" * 32 + " " + "f" * 64)
        self.assertEqual(foundry.notify(self.path, old)["status"], "stale")
        self.assertEqual(self.step(), gate)
        self.assertEqual(foundry.notify(self.path, notice)["status"], "applied")
        self.assertEqual(foundry.notify(self.path, notice)["status"], "applied")
        self.assertEqual(foundry.outcome(self.path, {"request": notice["request"]})["status"], "applied")
        self.assertEqual(self.step()["pending"], "start-worker-c")
        self.assertEqual(self.port.started, [TARGETS[0]] * 2 + [TARGETS[1]] * 3)
        crew = [
            {"handle": f"{1:032x}", "label": "Lead", "primary": True},
            {"handle": f"{2:032x}", "label": "Worker A", "primary": False},
            {"handle": f"{3:032x}", "label": "Worker B", "primary": False},
            {"handle": f"{4:032x}", "label": "Reviewer", "primary": False},
        ]
        self.assertEqual(foundry.groups(self.path, {})["groups"][0]["members"], crew)
        self.assertIsNone(self.step()["pending"])
        crew[2] = {"handle": f"{5:032x}", "label": "Worker C", "primary": False}
        self.assertEqual(foundry.groups(self.path, {})["groups"][0]["members"], crew)
        done = self.until("done")
        self.assertEqual((done["completed"], done["total"], done["returns"]), (30, 171, 1))
        self.assertEqual((done["effects"], len(self.port.requests)), (69, 69))
        self.assertEqual(done["evidence"], "f" * 64)
        self.assertEqual(self.step(), done)
        self.assertEqual(self.port.calls, [])
        for n in range(1, 31):
            worker = 2 if n % 2 else 3 if n < 15 else 5
            self.assertEqual(self.port.requests[f"make-{n}-1"]["session"], f"{worker:032x}")
            self.assertEqual(self.port.requests[f"review-{n}-1"]["session"], f"{4:032x}")
        self.assertEqual(self.port.receipts["review-20-1"]["result"], 0)
        self.assertEqual(self.port.receipts["review-20-2"]["result"], 1)
        self.assertEqual(self.port.requests["make-20-2"]["session"], f"{5:032x}")
        for i in range(256):
            page = self.event("next" if i % 2 == 0 else "prev")
            self.assertEqual(foundry.command(self.path, page)["status"], "applied")
        self.assertEqual(foundry.outcome(self.path, {"request": old["request"]})["status"], "absent")
        self.assertEqual(foundry.notify(self.path, notice)["status"], "applied")
        self.assertEqual(self.step()["status"], "done")

    def test_lost_response_migration_and_late_result(self):
        edit = self.begin()
        self.port.crash = "seed"
        with self.assertRaises(ConnectionError):
            self.until("build")
        receipt = self.port.receipts["seed"]
        result = receipt.pop("result")
        waiting = self.step()
        self.assertIsNone(waiting["total"])
        self.assertEqual(waiting["pending"], "seed")
        for old, new in ((1, 2), (2, 1)):
            self.assertEqual(foundry.migrate(self.path, {"from": old, "to": new}), {"schema": new})
            self.assertEqual(foundry.outcome(self.path, {"request": edit["request"]})["status"], "applied")
            self.assertEqual(self.step(), waiting)
            self.assertEqual(self.port.calls, ["receipt", "events"])
        receipt["result"] = result
        self.assertEqual(self.step()["total"], 24)

    def test_initial_event_gap_leaves_first_submission_for_next_step(self):
        self.begin()
        self.port.pages = [{"gap": True}, {"cursor": 8, "sessions": []},
                           {"gap": False, "cursor": 8, "events": []}]
        self.assertEqual(self.step()["effects"], 0)
        self.assertEqual(self.port.calls, ["targets", "events", "snapshot"])
        self.assertEqual(self.step()["pending"], "start-1")
        self.assertEqual(self.port.reads, [{"op": "events", "after": 0}, {"op": "snapshot"},
                                          {"op": "events", "after": 8}])

    def test_member_events_survive_steps_without_settling_a_send_or_changing_offers(self):
        self.assertEqual(foundry.API["session.events"], 1)
        self.start_crew()
        receipt = self.port.receipts["seed"]
        result = receipt.pop("result")
        waiting = self.step()
        lead, worker = self.member("Lead"), self.member("Worker A")
        before = foundry.view(self.path, worker)
        self.port.reads.clear()
        self.port.pages = [
            dict(gap=False, cursor=5, events=[
                dict(seq=1, session=lead["member"], kind="turn_started", id="seed"),
                dict(seq=2, session=worker["member"], kind="attention", id=None),
                dict(seq=3, session=lead["member"], kind="result", id="seed"),
                dict(seq=4, session=worker["member"], kind="private", id="hidden"),
                dict(seq=5, session="f" * 32, kind="exit", id=None),
            ]),
            {"gap": True},
            dict(cursor=30, sessions=[dict(handle=lead["member"], active="seed", extra="hidden"),
                                      dict(handle=worker["member"], active=None)]),
            dict(gap=False, cursor=31, events=[dict(seq=31, session=lead["member"], kind="exit", id=None)]),
        ]
        self.assertEqual(self.step(), waiting)
        self.assertEqual(foundry.view(self.path, worker), dict(before, rows=[
            *before["rows"], dict(label="Last observed", value="Attention requested")]))
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Result reported")
        self.assertEqual(self.step(), waiting)
        self.assertEqual(foundry.view(self.path, worker), before)
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Request active at refresh")
        self.assertEqual(self.step(), waiting)
        self.assertEqual(foundry.view(self.path, lead)["rows"][-1]["value"], "Session exited")
        self.assertEqual(self.port.reads, [{"op": "events", "after": 0}, {"op": "events", "after": 5},
                                          {"op": "snapshot"}, {"op": "events", "after": 30}])
        self.assertEqual(self.step(), waiting)  # A refused event read hides the old label.
        self.assertNotIn("Last observed", str(foundry.view(self.path, lead)))
        receipt["result"] = result
        self.assertEqual(self.step()["total"], 24)

    def test_activity_is_a_fresh_pending_send_hint_only(self):
        self.assertEqual(foundry.API["session.activity"], 1)
        self.start_crew()
        receipt = self.port.receipts["seed"]
        result = receipt.pop("result")
        waiting = self.step()
        original = foundry.view(self.path, PAGE)
        sample = dict(state="idle", since=1, sampled=1000)
        with patch.object(foundry.time, "time", return_value=1120) as clock:
            for state, hint in (("idle", "Session idle"), ("working", "Session working"),
                                ("needs_attention", "Needs attention"), ("unreadable", "Activity unavailable"),
                                ("exited", "Session exited")):
                receipt["activity"] = dict(sample, state=state)
                self.assertEqual(self.step(), waiting)
                self.assertEqual(self.port.calls, ["receipt", "events"])
                view = foundry.view(self.path, PAGE)
                self.assertEqual(view["rows"][1], {"label": "Pending", "value": "seed  /  " + hint})
                self.assertEqual(view["actions"], original["actions"])
                self.assertEqual(len(view["rows"]), 12)
            # A stopped operator cannot keep the last observation on screen indefinitely.
            clock.return_value = 1121
            self.assertEqual(foundry.view(self.path, PAGE), original)
            clock.return_value = 1120
            for invalid in (None, {}, "idle", dict(sample, state=[]), dict(sample, state="done"),
                            dict(sample, since=True), dict(sample, sampled=1000.0), dict(sample, since=1001),
                            dict(sample, sampled=999), dict(sample, sampled=1121), dict(sample, message="private")):
                receipt["activity"] = invalid
                self.assertEqual(self.step(), waiting)
                self.assertEqual(foundry.view(self.path, PAGE), original)
            receipt["activity"] = sample
            self.assertEqual(self.step(), waiting)
            del receipt["activity"]
            self.assertEqual(self.step(), waiting)
            self.assertEqual(foundry.view(self.path, PAGE), original)
            receipt.update(status="unknown", activity=sample)
            self.assertEqual(self.step(), waiting)
            self.assertEqual(foundry.view(self.path, PAGE), original)
            receipt.update(status="confirmed", result=result)
            self.assertEqual(self.step()["total"], 24)
            self.assertNotIn("Session idle", str(foundry.view(self.path, PAGE)))
            self.assertEqual(self.step()["pending"], "make-1-1")
            self.assertNotIn("Session idle", str(foundry.view(self.path, PAGE)))

    def test_title_upgrade_settles_pending_lead_start(self):
        self.begin()
        self.assertEqual(self.step()["pending"], "start-1")
        page = foundry.view(self.path, PAGE)
        source = Path(foundry.__file__).read_text(encoding="utf-8")
        program = self.path.with_name("foundry_v2.py")
        program.write_text(source.replace('"title": "Foundry"', '"title": "Foundry v2"'),
                           encoding="utf-8")
        spec = importlib.util.spec_from_file_location("foundry_v2", program)
        upgraded = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(upgraded)
        self.assertEqual(upgraded.API, foundry.API)
        self.assertEqual(upgraded.migrate(self.path, {"from": 1, "to": 2}), {"schema": 2})
        self.assertEqual(upgraded.view(self.path, PAGE), dict(page, title="Foundry v2"))
        self.port.calls.clear()
        report = upgraded.native_step(self.path, self.port)
        self.assertEqual((report["pending"], report["effects"]), (None, 1))
        self.assertEqual(self.port.calls, ["receipt", "events"])
        self.assertEqual(upgraded.native_step(self.path, self.port)["pending"], "start-worker-a")

    def test_legacy_lead_start_retains_its_receipt(self):
        self.begin()
        with patch.object(foundry, "LEAD_START", "a"):
            self.assertEqual(self.step()["pending"], "a")
        self.assertIsNone(self.step()["pending"])
        self.assertEqual(self.port.calls, ["receipt", "events"])
        self.assertEqual(self.step()["pending"], "start-worker-a")

    def test_no_reissue_when_receipt_disappears(self):
        self.begin()
        self.assertEqual(self.step()["pending"], "start-1")
        self.port.receipts["start-1"] = {"status": "unknown"}
        self.assertEqual(self.step()["pending"], "start-1")
        self.port.receipts["start-1"] = {"status": "absent"}
        report = self.step()
        self.assertEqual(report["status"], "blocked")
        self.assertEqual(self.port.calls, ["receipt", "events"])
        self.assertEqual(self.step(), report)
        self.assertEqual(self.port.calls, [])

    def test_refusal_cannot_advance_job(self):
        self.begin()
        self.step()
        self.port.receipts["start-1"] = {"status": "refused", "reason": "inactive"}
        report = self.step()
        self.assertEqual(report["status"], "blocked")
        self.assertIn("inactive", report["reason"])
        self.assertEqual(report["completed"], 0)

    def test_bad_contract_never_launches(self):
        self.begin()
        def unsupported(request):
            self.assertEqual(request, {"op": "targets"})
            return {"status": "refused", "reason": "unsupported"}
        report = foundry.native_step(self.path, unsupported)
        self.assertEqual((report["status"], report["effects"]), ("blocked", 0))

    def test_reused_session_is_not_a_replacement(self):
        self.begin()
        gate = self.until("build")
        notice = {"request": uuid.uuid4().hex, "value": gate["ticket"] + " " + "e" * 64}
        foundry.notify(self.path, notice)
        self.step()
        self.port.receipts["start-worker-c"] = self.port.receipts["start-worker-b"]
        report = self.step()
        self.assertEqual((report["status"], report["completed"]), ("blocked", 15))

    def test_unexpected_approval_cannot_advance_bad_sum(self):
        self.begin()
        gate = self.until("build")
        foundry.notify(self.path, {"request": uuid.uuid4().hex,
                                   "value": gate["ticket"] + " " + "e" * 64})
        for _ in range(25):
            if self.step()["pending"] == "review-20-1":
                break
        self.port.receipts["review-20-1"]["result"] = 1
        report = self.step()
        self.assertEqual((report["status"], report["completed"]), ("blocked", 19))


class CompanionRenewal(unittest.TestCase):
    # Keep the exported SDK importable until the last worker starts.
    # The channel loads its macOS sandbox module at worker launch.
    @patch.dict(sys.modules)
    def test_deadline_changes_consent_without_resetting_attempts_or_pending_lookups(self):
        root = Path(__file__).resolve().parents[2]
        with patch.object(sys, "path", [str(root), *sys.path]):
            from scripts.extensions.provider_lab import test_session_desktop
        if not test_session_desktop.ISOLATED:
            self.skipTest("Opt in to the desktop sandbox")
        installed = test_session_desktop.Installed()
        self.addCleanup(installed.doCleanups)
        installed.setUp()
        _, active, kit, gate, _, _, companion = installed._foundry_with_pending_build()
        tool = runpy.run_path(str(kit / "tool.py"))
        sdk = tool["session_desktop"]
        manager = test_session_desktop.manager
        document = installed.root.parent / "evidence"

        fields = {"evidence": str(document)}

        def renew():
            previous = active["session"]["expires"]
            deadline = previous + 43200

            def owner(machine, argv, data=None):
                self.assertEqual(machine, installed.machine)
                if argv[2] == "--describe":
                    return dict(sessionAuthority=dict(api="session.owner/1", renew=True))
                self.assertEqual(argv[2], "renew")
                request = json.loads(data)
                self.assertEqual(request["approval"]["expires"], previous)
                return dict(status="eligible" if request.get("check") else "renewed", grant=request["grant"],
                            request=request["request"], expires=deadline)

            with patch.object(time, "time", return_value=previous - 43200), \
                    patch.object(manager.Host, "_call", side_effect=owner):
                renewed, = installed.request("renew", id=active["id"], generation=active["generation"],
                                             digest=active["digest"], previous=str(previous),
                                             expires=str(deadline))["providers"]
            self.assertEqual(renewed["generation"], active["generation"])
            self.assertEqual(renewed["session"]["expires"], deadline)
            active.update(renewed)
            return time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(deadline))

        worker = tool["channel"].Worker
        invoke = worker.invoke
        calls = []

        def interrupt(instance, host, method, event):
            calls.append((method, event["request"]))
            if committed:
                invoke(instance, host, method, event)
            raise TimeoutError

        for attempt, committed in enumerate((False, True), 1):
            document.write_bytes(b"verified synthetic build")
            prior = companion("attest", fields)
            deadline = renew()
            self.assertEqual(companion("attest", fields, expect=prior["scopeSha256"])["status"], "refused")
            fresh = companion("attest", fields)
            self.assertIn(dict(label="Approval expires", value=deadline), fresh["review"])
            self.assertIn(dict(label="Confirmation attempt", value=f"{attempt} of 4"), fresh["review"])
            application = dict(version=1, registry=str(installed.root), provider=active["id"],
                               digest=active["digest"], generation=active["generation"], operation="attest",
                               values=fields, expect=fresh["scopeSha256"])
            with patch.object(worker, "invoke", interrupt):
                self.assertEqual(tool["handle"](application)["status"], "unknown")
            document.unlink()
            pending = companion("recover")
            deadline = renew()
            self.assertEqual(companion("recover", expect=pending["scopeSha256"])["status"], "refused")
            lookup = companion("recover")
            self.assertIs(lookup["lookupOnly"], True)
            self.assertIn(dict(label="Approval expires", value=deadline), lookup["review"])
            self.assertNotIn(gate["ticket"], json.dumps(lookup))
            self.assertEqual(companion("recover", expect=lookup["scopeSha256"])["status"], "done")
            with sdk.local_tool(installed.root, active["id"], active["digest"]) as host:
                with host._lock():
                    notes = list(host.db.execute("SELECT guest,status FROM notifications ORDER BY rowid"))
                    self.assertEqual(calls, [("notify", n["guest"]) for n in notes])
                    self.assertEqual([n["status"] for n in notes], ["refused", "applied"][:attempt])
                    self.assertFalse(host.unsettled())
        self.assertIn("Recorded evidence", companion()["message"])


if __name__ == "__main__":
    unittest.main()
