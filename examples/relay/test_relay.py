"""Local standard-library tests. Run python3 -B -m unittest -v test_relay."""

import json
from pathlib import Path
import re
import sqlite3
import tempfile
import unittest

import relay


PAGE = {"surface": "page", "selection": None}
TAB = {"surface": "tab", "selection": "d" * 32}
TARGETS = ["a" * 32, "b" * 32]
TEXT = re.compile(r"Relay job=([0-9]{2}) phase=([a-z]+) role=([a-z-]+) attempt=([0-9]+)")
NATIVE = re.compile(r"Relay job (\d+), ([a-z]+) attempt (\d+) as ([a-z-]+)\. This request only\. (.+)")


class LostReply(Exception):
    pass


class Port:
    """A fake peer with separate receipt and session state. No Zerus dependencies."""

    def __init__(self, case, native=False):
        self.test = case
        self.native = native
        self.targets = TARGETS
        self.sessions = {}
        self.log = {}
        self.receipts = {}
        self.active = {}
        self.messages = []
        self.drop_after_delivery = False
        self.unknown = set()
        self.refuse = False
        self.before_effect = None
        self.starts = 0

    def tick(self):
        self.calls = []
        self.issued = False
        run = relay.native_step if self.native else relay.step
        return run(self.test.path, self)

    def __call__(self, req):
        self.calls.append(req)
        self.test.assertLessEqual(len(self.calls), 4)
        self.test.assertLessEqual(len(json.dumps(req).encode()), 4096)
        op = req["op"]
        if op == "targets":
            self.test.assertEqual(req, {"op": "targets"})
            return {"targets": self.targets}
        if op == "receipt":
            self.test.assertEqual(set(req), {"op", "request"})
            body = req["request"]
            rid = body["id"]
            if rid in self.log:
                self.test.assertEqual(self.log[rid], body)
            if rid in self.unknown:
                return {"status": "unknown"}
            return dict(self.receipts.get(rid, {"status": "absent"}))

        self.test.assertFalse(self.issued)
        self.issued = True
        self.test.assertEqual(self.calls[-2], {"op": "receipt", "request": req})
        rid = req["id"]
        self.test.assertRegex(rid, r"^[a-z0-9.-]{1,64}$")
        self.test.assertNotIn(rid, self.log)
        if self.before_effect:
            self.before_effect(req)
        self.log[rid] = dict(req)
        if self.refuse:
            reply = {"status": "refused", "reason": "denied"}
        elif op == "start":
            self.test.assertEqual(set(req), {"op", "id", "target"})
            self.test.assertIn(req["target"], TARGETS)
            self.test.assertLess(len(self.sessions), 4)
            self.starts += 1
            handle = "%032x" % self.starts
            self.sessions[handle] = req["target"]
            reply = {"status": "confirmed", "session": handle}
        else:
            self.test.assertEqual(op, "send")
            self.test.assertEqual(set(req), {"op", "id", "session", "text"})
            handle = req["session"]
            self.test.assertNotIn(handle, self.active.values())
            self.test.assertIn(handle, self.sessions)
            self.test.assertLessEqual(len(req["text"].encode()), 256)
            match = (NATIVE if self.native else TEXT).fullmatch(req["text"])
            self.test.assertIsNotNone(match)
            if self.native:
                n, phase, attempt, role, _ = match.groups()
            else:
                n, phase, role, attempt = match.groups()
            n, attempt = int(n), int(attempt)
            expected = {"plan": "lead", "build": "lead", "review": "reviewer",
                        "implement": "worker-a" if n % 2 else "worker-b"}[phase]
            self.test.assertEqual(role, expected)
            self.test.assertEqual(self.sessions[handle],
                                  TARGETS[0 if role in ("lead", "worker-a") else 1])
            self.active[rid] = handle
            self.messages.append((n, phase, attempt, handle, rid))
            reply = {"status": "confirmed", "result": None}
        self.receipts[rid] = reply
        if self.drop_after_delivery:
            self.drop_after_delivery = False
            raise LostReply
        return dict(reply)

    def finish(self, rid, result=1):
        handle = self.active.pop(rid)
        if result is None:
            del self.sessions[handle]
            self.receipts[rid]["cancelled"] = True
        else:
            self.receipts[rid]["result"] = result


class RelayTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "relay.db"
        self.port = Port(self)

    def send(self, key, action, status, value=None, context=PAGE, revision=None):
        if revision is None:
            revision = relay.view(self.path, context)["revision"]
        event = dict(context, request="%032x" % key, revision=revision, id=action)
        if value is not None:
            event["value"] = value
        self.assertEqual(relay.command(self.path, event), {"status": status})
        self.assertEqual(relay.outcome(self.path, {"request": event["request"]}),
                         {"status": status})
        return event

    def check_page(self, number):
        doc = relay.view(self.path, PAGE)
        self.assertEqual(doc, relay.view(self.path, PAGE))
        self.assertEqual(len(doc["rows"]), 12)
        self.assertEqual(len(doc["graph"]), 10)
        self.assertEqual(doc["rows"][1]["label"], "Page %d of 3" % number)
        visible = set()
        for node in doc["graph"]:
            self.assertTrue(set(node["after"]) <= visible)
            self.assertNotIn(node["id"], visible)
            visible.add(node["id"])
        return doc

    def test_missing_database_does_not_prove_a_command_was_absent(self):
        self.check_page(1)
        self.path.unlink()
        self.assertEqual(relay.outcome(self.path, {"request": "f" * 32}), {"status": "unknown"})
        with self.assertRaisesRegex(ValueError, "Missing provider database"):
            relay.view(self.path, PAGE)
        self.assertEqual(relay.outcome(self.path, {"request": "f" * 32}), {"status": "unknown"})
        self.assertFalse(self.path.exists())

    def test_views_commands_and_replay(self):
        page = self.check_page(1)
        self.assertEqual(len(self.port.log), 0)
        self.assertEqual(relay.outcome(self.path, {"request": "f" * 32}), {"status": "absent"})
        edit = self.send(1, "edit", "applied", "08 03")
        edited = self.check_page(1)
        self.assertGreater(edited["revision"], page["revision"])
        self.assertEqual(edited["graph"][7]["after"], ["j03"])
        self.assertEqual(relay.command(self.path, edit), {"status": "applied"})
        self.assertEqual(relay.command(self.path, dict(edit, value="08 04")), {"status": "refused"})
        self.assertEqual(relay.outcome(self.path, {"request": edit["request"]}),
                         {"status": "applied"})
        self.assertEqual(self.check_page(1), edited)
        self.send(2, "next", "stale", revision=page["revision"])
        self.send(3, "previous", "refused")
        self.send(4, "next", "refused", context=TAB)
        self.send(5, "next", "refused", context=dict(PAGE, selection=TAB["selection"]))
        self.assertEqual(relay.view(self.path, TAB)["rows"][1]["value"], TAB["selection"])
        self.send(6, "next", "applied")
        self.check_page(2)
        for key, value in enumerate(["15 12", "17 14", "08 01", "18 19", "18 18", "18"], 7):
            self.send(key, "edit", "refused", value)
        self.send(13, "edit", "applied", "18 17")
        self.send(14, "next", "applied")
        self.check_page(3)
        self.send(15, "next", "refused")
        self.send(16, "previous", "applied")
        self.check_page(2)
        self.send(17, "previous", "applied")
        self.check_page(1)

    def round_trip(self):
        for old, new in [(1, 2), (2, 1)]:
            self.assertEqual(relay.migrate(self.path, {"from": old, "to": new}),
                             {"schema": new})

    def test_plan_exit_revision_and_build(self):
        command = self.send(1, "edit", "applied", "08 03")
        seen = set()
        finished = set()
        built = False
        attempts = {}
        for _ in range(150):
            report = self.port.tick()
            if report["status"] == "complete":
                break
            self.assertNotEqual(report["status"], "blocked")
            for n, phase, attempt, handle, rid in self.port.messages:
                if rid in seen:
                    continue
                seen.add(rid)
                attempts.setdefault((n, phase), []).append((attempt, handle, rid))
                if n == 8:
                    self.assertIn(3, finished)
                if n == 15:
                    self.assertTrue(set(range(1, 15)) <= finished)
                if n > 15:
                    self.assertTrue(built)
                if phase == "build":
                    self.assertEqual(n, 15)
                    self.assertEqual(len(self.port.active), 1)
                    self.round_trip()
                    for _ in range(4):
                        self.assertEqual(self.port.tick()["waiting"], "build")
                        self.assertFalse(self.port.issued)
                    built = True
                if (n, phase, attempt) == (2, "implement", 1):
                    self.port.finish(rid, None)
                elif (n, phase, attempt) == (3, "review", 1):
                    self.port.finish(rid, 2)
                else:
                    self.port.finish(rid)
                    if phase == "review":
                        finished.add(n)
        self.assertEqual(report, {"status": "complete", "done": 30, "total": 30})
        self.assertEqual(finished, set(range(1, 31)))
        self.assertEqual(self.port.starts, 5)
        self.assertEqual(len(self.port.messages), 65)
        self.assertEqual([x[0] for x in attempts[3, "implement"]], [1, 2])
        self.assertEqual([x[0] for x in attempts[3, "review"]], [1, 2])
        first, second = attempts[2, "implement"]
        self.assertNotEqual(first[1], second[1])
        self.assertNotEqual(first[2], second[2])
        self.assertEqual(relay.command(self.path, command), {"status": "applied"})
        self.assertEqual(self.check_page(1)["rows"][0]["value"], "30/30 complete")
        self.assertEqual(self.port.tick(), report)
        self.assertEqual(self.port.calls, [])
        self.assertLess(self.path.stat().st_size, 16 * 1024 * 1024)

    def test_parallel_branches_and_fair_polling(self):
        for _ in range(7):
            self.port.tick()
            for rid in list(self.port.active):
                self.port.finish(rid)
        self.port.tick()
        self.port.tick()
        self.assertEqual(len(self.port.active), 2)
        self.assertEqual({m[0] for m in self.port.messages[-2:]}, {2, 3})
        self.send(99, "edit", "refused", "03 02")
        held, free = list(self.port.active)
        self.port.finish(free)
        self.port.tick()
        self.assertIn(held, self.port.active)
        self.assertEqual(self.port.messages[-1][:2], (3, "review"))

    def test_native_integers_review_and_build(self):
        port = Port(self, native=True)
        answers = {}
        for _ in range(150):
            report = port.tick()
            self.assertNotEqual(report["status"], "blocked", report)
            if report["status"] == "complete":
                break
            for rid in list(port.active):
                text = port.log[rid]["text"]
                self.assertIn("Do not inspect or edit files.", text)
                job, phase, attempt, _, task = NATIVE.fullmatch(text).groups()
                n = int(job)
                if phase == "plan":
                    self.assertIn("Count the integers from 1 through 30 inclusive.", task)
                    result = 30
                elif phase == "build":
                    self.assertEqual(n, 15)
                    self.assertIn("sum of the squares of all integers from 1 through 30 inclusive.", task)
                    self.round_trip()
                    self.assertEqual(port.tick()["waiting"], "build")
                    result = 9455
                elif phase == "implement":
                    if n > 15:
                        self.assertIn((15, "build", "1"), answers)
                    extra = n == 20 and attempt == "1"
                    self.assertIn(f"Compute {n} squared" + (" plus 1." if extra else "."), task)
                    result = n * n + int(extra)
                else:
                    candidate = answers[n, "implement", attempt]
                    self.assertIn(f"Check whether {candidate} equals {n} squared.", task)
                    self.assertIn("Return 1 if equal or 2 if unequal.", task)
                    result = 1 if candidate == n ** 2 else 2
                answers[n, phase, attempt] = result
                port.finish(rid, result)
        self.assertEqual(report, {"status": "complete", "done": 30, "total": 30})
        self.assertEqual(len(port.log), 68)
        self.assertEqual(len(answers), 64)
        self.assertEqual([answers[20, phase, attempt] for attempt in ("1", "2")
                          for phase in ("implement", "review")], [401, 2, 400, 1])
        self.assertEqual(port.tick(), report)
        self.assertEqual(port.calls, [])
        with self.assertRaises(ValueError):
            relay.step(self.path, self.fail)

    def test_native_checks_integers_instead_of_accepting_simulator_codes(self):
        for value in (1, 2, 0, 0xffffffff, -1, 0x100000000, True, 30.0, "30"):
            with self.subTest(value=value):
                self.path = self.path.with_name("answer-" + repr(value))
                port = Port(self, native=True)
                for _ in range(5):
                    port.tick()
                port.finish(next(iter(port.active)), value)
                report = port.tick()
                self.assertEqual(report["status"], "blocked")
                self.assertEqual(port.tick(), report)
                self.assertFalse(port.calls)

    def test_native_review_must_match_the_actual_candidate(self):
        port = Port(self, native=True)
        for result in (30, 1, 2):
            for _ in range(5):
                port.tick()
                if port.active:
                    break
            port.finish(next(iter(port.active)), result)
        report = port.tick()
        self.assertEqual(report["status"], "blocked")
        self.assertIn("review returned 2, expected 1", report["reason"])

    def test_edit_changes_execution_order(self):
        self.send(1, "edit", "applied", "04 01")
        # Leave review 02 unresolved. Without the edit, 04 must still wait on it.
        held = None
        for _ in range(15):
            self.port.tick()
            for rid in list(self.port.active):
                text = self.port.log[rid]["text"]
                if "job=02 phase=review" in text:
                    held = rid
                elif "job=04 phase=implement" in text:
                    self.assertIn(held, self.port.active)
                    return
                else:
                    self.port.finish(rid)
        self.fail("Job 04 did not follow its edited dependency")

    def test_unknown_before_submission_then_absent(self):
        self.port.unknown.add("relay.1")
        self.port.tick()
        prepared = self.port.calls[-1]["request"]
        self.assertEqual(self.port.log, {})
        self.port.tick()
        self.assertFalse(self.port.issued)
        self.port.unknown.clear()
        self.port.tick()
        self.assertEqual(self.port.calls[-1], prepared)
        self.assertEqual(self.port.starts, 1)

    def test_confirmed_receipt_disappears(self):
        for _ in range(5):
            self.port.tick()
        rid = next(iter(self.port.active))
        del self.port.receipts[rid]
        self.assertEqual(self.port.tick()["status"], "blocked")
        self.assertFalse(self.port.issued)
        self.assertEqual(len(self.port.messages), 1)

    def test_lost_dispatch_then_absent_is_never_replayed(self):
        port = Port(self, native=True)
        port.drop_after_delivery = True
        with self.assertRaises(LostReply):
            port.tick()
        self.round_trip()
        port.receipts.clear()
        self.assertEqual(port.tick()["status"], "blocked")
        self.assertEqual(port.calls, [{"op": "receipt", "request": next(iter(port.log.values()))}])

    def test_uncertain_delivery_survives_migrations(self):
        self.port.targets = TARGETS[:1]
        self.assertEqual(self.port.tick()["waiting"], "targets")
        self.port.targets = TARGETS
        for _ in range(4):
            self.port.tick()

        def verify_durable(request):
            db = sqlite3.connect(self.path, timeout=0)
            try:
                raw = db.execute("SELECT body FROM effects WHERE state = 'issued'").fetchone()
                self.assertEqual(json.loads(raw[0]), request)
            finally:
                db.close()

        self.port.before_effect = verify_durable
        self.port.drop_after_delivery = True
        with self.assertRaises(LostReply):
            self.port.tick()
        rid = next(iter(self.port.active))
        self.port.unknown.add(rid)
        self.round_trip()
        for _ in range(3):
            self.port.tick()
            self.assertFalse(self.port.issued)
        self.port.unknown.clear()
        self.port.tick()
        self.assertEqual(len(self.port.messages), 1)
        self.port.finish(rid)
        self.port.tick()
        self.assertEqual(self.port.messages[-1][:2], (1, "implement"))

    def test_refusal(self):
        self.port.refuse = True
        self.assertEqual(self.port.tick()["status"], "blocked")
        self.assertEqual(self.port.tick()["status"], "blocked")
        self.assertEqual(len(self.port.log), 1)

    def test_second_revision_blocks(self):
        for _ in range(15):
            report = self.port.tick()
            if report["status"] == "blocked":
                break
            for rid in list(self.port.active):
                self.port.finish(rid, 2 if "phase=review" in self.port.log[rid]["text"] else 1)
        self.assertEqual(report["status"], "blocked")
        self.assertEqual(len(self.port.messages), 5)


if __name__ == "__main__":
    unittest.main()
