"""Contract tests with a delayed, in-memory session/1 operator."""

import importlib.util
import json
import re
import tempfile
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
    def __init__(self):
        self.requests = {}
        self.receipts = {}
        self.started = []
        self.calls = []
        self.crash = None

    def __call__(self, request):
        self.calls.append(request["op"])
        if request["op"] == "targets":
            return {"targets": TARGETS}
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
        self.assertEqual(foundry.groups(self.path, {}), {"groups": [{
            "id": "main", "label": "Foundry batch",
            "members": [{"handle": f"{1:032x}", "label": "Lead", "primary": True}],
        }]})
        self.assertEqual(self.path.read_bytes(), before)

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
            self.assertEqual(self.port.calls, ["receipt"])
        receipt["result"] = result
        self.assertEqual(self.step()["total"], 24)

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
        self.assertEqual(self.port.calls, ["receipt"])
        self.assertEqual(upgraded.native_step(self.path, self.port)["pending"], "start-worker-a")

    def test_legacy_lead_start_retains_its_receipt(self):
        self.begin()
        with patch.object(foundry, "LEAD_START", "a"):
            self.assertEqual(self.step()["pending"], "a")
        self.assertIsNone(self.step()["pending"])
        self.assertEqual(self.port.calls, ["receipt"])
        self.assertEqual(self.step()["pending"], "start-worker-a")

    def test_no_reissue_when_receipt_disappears(self):
        self.begin()
        self.assertEqual(self.step()["pending"], "start-1")
        self.port.receipts["start-1"] = {"status": "unknown"}
        self.assertEqual(self.step()["pending"], "start-1")
        self.port.receipts["start-1"] = {"status": "absent"}
        report = self.step()
        self.assertEqual(report["status"], "blocked")
        self.assertEqual(self.port.calls, ["receipt"])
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


if __name__ == "__main__":
    unittest.main()
