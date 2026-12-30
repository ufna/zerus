"""Transfer a live job ledger between two policies using simulated owners."""

from contextlib import closing
from hashlib import sha256
import importlib.util
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import relay_team
from test_queue_proof import Fixture, uid

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    from scripts.extensions.provider_lab import session_update, views


TARGETS = ["a"*32, "b"*32]
SESSIONS = ["1"*32, "2"*32]
ORDER = ["start-1", "start-2", "job-1", "job-2", "job-3", "job-5", "job-6", "job-4", "job-7", "job-8"]
ANSWERS = [19, 23, 49, 36, 102, 30, 107, 161]


def build(root, policy):
    source = Path(__file__).with_name("relay_team.py")
    file = root / (policy + ".py")
    file.write_bytes(source.read_bytes() + b"\n" + source.with_name(policy + "_ready.py").read_bytes())
    spec = importlib.util.spec_from_file_location(policy, file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class RelayTeam(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name)
        self.path = self.root / "checkpoint"
        self.first = build(self.root, "first")
        self.last = build(self.root, "last")
        self.targets = TARGETS.copy()
        self.effects, self.answers = {}, {}

    def port(self, question):
        self.calls += 1
        self.assertLessEqual(self.calls, 4)
        op = question["op"]
        if op == "targets":
            return dict(targets=self.targets)
        if op == "receipt":
            body = question["request"]
            if body["id"] not in self.effects:
                return {"status": "absent"}
            self.assertEqual(self.effects[body["id"]], body)
            return self.answers[body["id"]]
        self.assertIn(op, ("start", "send"))
        self.assertNotIn(question["id"], self.effects)
        # A concurrent reader can already find this exact intent at admission.
        saved = relay_team.read_state(self.path)["history"][-1]
        self.assertEqual((saved["request"], saved["reply"]), (question, None))
        if op == "start":
            reply = dict(session=SESSIONS[self.targets.index(question["target"])])
        else:
            add, left, join, right = question["text"].split()
            self.assertEqual((add, join), ("Add", "and"))
            reply = dict(result=int(left) + int(right))
        self.effects[question["id"]] = question
        self.answers[question["id"]] = dict(status="confirmed", **reply)
        return {"status": "unknown"}

    def step(self, module, port=None):
        self.calls = 0
        return module.native_step(self.path, port or self.port)

    def launch(self):
        for key in ORDER[:2]:
            self.assertEqual(self.step(self.first)["pending"], key)
            self.assertEqual(self.step(self.first), dict(status="waiting", completed=0, pending=None))

    def test_selectors_operate_on_offered_order(self):
        ready = [67, 1, 202, 9]
        self.assertEqual(self.first.choose(ready), 67)
        self.assertEqual(self.last.choose(ready), 9)

    def test_policy_change_while_waiting_preserves_the_original_intent(self):
        self.launch()
        for index, key in enumerate(ORDER[2:]):
            program = self.last if 3 <= index < 5 else self.first
            self.assertEqual(self.step(program), dict(status="waiting", completed=index, pending=key))
            self.assertEqual(self.effects[key]["session"], SESSIONS[index % 2])
            self.assertEqual(self.answers[key]["result"], ANSWERS[index])
            successor = self.last if 2 <= index < 4 else self.first
            if program is not successor:
                # A bad answer from the previous generation cannot unlock a
                # dependent job or cause the successor to resend the prompt.
                before = self.path.read_bytes()
                self.answers[key]["result"] += 1
                self.assertEqual(self.step(successor), dict(status="blocked", completed=index, pending=key))
                self.assertEqual(self.path.read_bytes(), before)
                self.answers[key]["result"] -= 1
            result = self.step(successor)
            self.assertEqual(result["completed"], index + 1)
            self.assertIsNone(result["pending"])
        self.assertEqual(self.step(self.first), dict(status="done", completed=8, pending=None))
        self.assertEqual(list(self.effects), ORDER)
        history = relay_team.read_state(self.path)["history"]
        self.assertEqual([x["policy"] for x in history], ["first"]*5 + ["last"]*2 + ["first"]*3)
        self.assertEqual([x["reply"] for x in history], list(self.answers.values()))

    def test_interrupted_send_never_repeats_or_infers_completion(self):
        self.launch()

        def lose(request):
            reply = self.port(request)
            if request["op"] == "send":
                raise TimeoutError()
            return reply

        with self.assertRaises(TimeoutError):
            self.step(self.first, lose)
        for receipt in ({"status": "unknown"}, {"status": "confirmed"}):
            self.answers["job-1"] = receipt
            self.assertEqual(self.step(self.last), dict(status="waiting", completed=0, pending="job-1"))
        for receipt in ({"status": "absent"}, {"status": "refused"}, dict(status="confirmed", result=18),
                        dict(status="confirmed", result=19.0)):
            self.answers["job-1"] = receipt
            self.assertEqual(self.step(self.last)["status"], "blocked")
        self.assertEqual(list(self.effects), ORDER[:3])

    def test_changed_scope_or_invalid_history_stops_before_new_work(self):
        self.launch()
        self.targets.reverse()
        self.assertEqual(self.step(self.last)["status"], "blocked")
        self.targets.reverse()
        self.answers["start-1"] = dict(status="confirmed", session="3"*32)
        self.assertEqual(self.step(self.last)["status"], "blocked")
        state = relay_team.read_state(self.path)
        state["history"].append(dict(policy="first", reply=None,
                                     request=dict(op="send", id="job-8", session=SESSIONS[0], text="Add 137 and 24")))
        relay_team._save(self.path, state)
        self.assertEqual(self.step(self.first)["status"], "blocked")
        self.assertEqual(list(self.effects), ORDER[:2])

    def test_views_follow_the_original_sessions_and_do_not_change_state(self):
        self.assertEqual(self.first.groups(self.path, {})["groups"], [])
        self.launch()
        for key in ("job-1", "job-2"):
            self.assertEqual(self.step(self.first)["pending"], key)
            self.step(self.first)
        self.assertEqual(self.step(self.first)["pending"], "job-3")
        before = self.path.read_bytes()
        event = dict(surface="tab", selection="f"*32, member=SESSIONS[0])
        for program, title in ((self.first, "First ready"), (self.last, "Last ready")):
            roster = program.groups(self.path, {})
            self.assertEqual(roster["memberTabs"], 1)
            self.assertEqual([m["handle"] for m in roster["groups"][0]["members"]], SESSIONS)
            view = program.view(self.path, event)
            views.validate(view)
            self.assertEqual(view["title"], title)
            self.assertEqual(view["rows"][0], dict(label="Completed", value="2 of 8"))
            self.assertEqual(view["rows"][1], dict(label="Worker 1", value="Completed 1"))
            self.assertEqual(view["actions"], [])
        self.assertEqual(before, self.path.read_bytes())

    @unittest.skipUnless(sys.platform == "linux" and any(
        os.environ.get(name) == "1" for name in ("ZERUS_LAB_BWRAP", "ZERUS_TEST_BWRAP")),
        "requires opt-in Linux Bubblewrap")
    def test_operator_drains_each_transfer_in_the_sandbox(self):
        a, b = Path(self.first.__file__), Path(self.last.__file__)
        review = dict(package="trial.relay", project=uid(), sha256=sha256(a.read_bytes()).hexdigest(),
                      expires=int(time.time()) + 600, limit=10,
                      targets=[dict(machine=uid(), slots=[dict(agent="codex", folder="/tmp")]) for _ in TARGETS])
        with closing(Fixture.install(self.root / "issuer", a, review, cli=self.root / "unused")) as host:
            host.origins = {}
            for index, key in enumerate(ORDER):
                self.assertEqual(host.step()["pending"], key)
                host.pump()
                if key == "job-3":
                    self.assertEqual(session_update.upgrade(host, b, sha256(b.read_bytes()).hexdigest()), "pending")
                if key == "job-6":
                    self.assertEqual(session_update.rollback(host, review["sha256"]), "pending")
                if index >= 2:
                    host.answer = ANSWERS[index - 2]
                host.pump()
                if key in ("job-3", "job-6"):
                    self.assertEqual(session_update.resume(host), "active")
                self.assertEqual(host.step()["completed"], max(0, index - 1))
            self.assertEqual(host.step()["status"], "done")
            audit = host.audit()
            self.assertEqual([row["id"] for row in audit], ORDER)
            self.assertEqual(len({row["request"] for row in audit}), 10)
            self.assertEqual(len({row["generation"] for row in audit}), 3)
            self.assertEqual(len(host.origins), 2)
            for generation in {row["generation"] for row in audit}:
                self.assertEqual(len({r["machine"] for r in audit
                                      if r["generation"] == generation and r["op"] == "send"}), 2)
