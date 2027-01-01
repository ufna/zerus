"""Source-operator model choices through the real sandbox and a scripted owner."""

import json
import os
import sys
import time
import unittest
from unittest.mock import patch

import control
import models
import test_control


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
class ModelFlow(unittest.TestCase):
    def setUp(self):
        team = self.team = test_control.Control()
        self.addCleanup(team.doCleanups)
        team.owner = self.owner
        team.setUp()
        self.starts, self.tickets, self.sent = [], {}, {}
        self.drift = False
        # Same model, different effort. Slot 2 wins the initial role tie.
        self.settings = [("planner", None), ("writer-x", "medium"), ("writer-x", "high"), ("critic", None)]
        for i, (model, effort) in enumerate(self.settings, 1):
            slot = team.scope["targets"][i-1]["slots"][0]
            del slot["existing"]
            slot.update(account=f"profile-{i}", model=model)
            if effort:
                slot["effort"] = effort
        team.config.write_bytes(control.encode(team.scope))
        self.assertEqual(team.install()["status"], "active")
        team.click("designer")
        team.click("members")
        team.click("pool", "writers 2,3")
        team.click("default-role", "writers")
        team.click("home")
        team.click("add", "Write the guide")

    def owner(self, argv, stdin):
        team = self.team
        self.assertEqual(argv[0], "/usr/bin/false")
        if argv[-1] == "version":
            return b"hgs"
        if argv[1] == "--expect-machine":
            self.assertEqual(argv[2:4], [team.machine, "inspect"])
            name = argv[4]
            number, slot = self.live[name]
            stale = self.drift and number == 3 and "--summary" in argv
            return control.encode(dict(team.origins[name], activity="idle", agent=slot["agent"], cwd=slot["folder"],
                                       account_id=slot["account"], model=slot["model"],
                                       effort="low" if stale else slot.get("effort")))
        self.assertEqual(argv[1:3], ["extension", "provider"])
        verb = argv[3]
        if verb == "--describe":
            return control.encode(dict(sessionAuthority=dict(api="session.owner/1",
                                                              observedModel=True, observedEffort=True)))
        if verb == "origin":
            self.assertIn(argv[4], self.live)
            return control.encode(team.origins[argv[4]])
        data = json.loads(stdin)
        if verb == "authorize":
            self.live = {}
            self.targets = {slot["target"]: (i, slot) for i, slot in enumerate(data["slots"], 1)}
            self.assertEqual([(s["model"], s.get("effort")) for s in data["slots"]], self.settings)
            return control.encode(dict(owner=team.machine, key=data["key"], grant=team.grant))
        request = data["request"]
        if verb in ("start", "send"):
            number, slot = self.targets[data["target"]]
            name = f"codex/fixture/member{number}"
            origin = team.origins[name]
            self.assertEqual(data["expected_model"], slot["model"])
            if "effort" in slot:
                self.assertEqual(data["expected_effort"], slot["effort"])
            else:
                self.assertNotIn("expected_effort", data)
        if verb == "start":
            self.assertNotIn(name, self.live)
            self.starts.append(number)
            origin["launch_id"] = request
            self.live[name] = (number, slot)
            answer = dict(status="started", owner=team.machine, request=request, name=name,
                          session_id=origin["session_id"], run_id=origin["run_id"])
        elif verb == "expect":
            self.assertNotIn(request, self.tickets)
            self.tickets[request] = test_control.ident()
            answer = dict(ticket=self.tickets[request])
        elif verb == "send":
            self.assertNotIn(request, self.sent)
            self.assertEqual(data["origin"], origin)
            self.assertEqual(self.live[name], (number, slot))
            wire = json.loads(data["wire"])
            self.assertEqual(wire["request_id"], request)
            self.assertIn(self.tickets[request], wire["text"])
            self.assertNotIn(slot["account"], wire["text"])
            self.assertNotIn("writer-x", wire["text"])
            self.sent[request] = (number, wire["text"].split(". ", 1)[0])
            answer = dict(status="submitted", request_id=request, digest=control.digest(data["wire"].encode()),
                          transport="terminal", **{k: origin[k] for k in ("name", "run_id", "conversation_id")})
        elif verb == "receipt":
            if self.drift and request not in self.sent:
                self.assertNotIn(request, self.tickets)
                return control.encode(dict(status="absent", active=True))
            # The reviewer sends the first attempt back for a correction.
            value = 0 if self.sent[request] == (4, "Review #1 A1") else 1
            answer = dict(status="confirmed", active=True, value=value)
        else:
            self.fail(verb)
        return control.encode(answer)

    def policy(self, action, stage="work", choice="writer-x@high", scope=None):
        if action == "outcome":
            return models.execute(models.parse(self.team.args(action, "--scope", scope)))
        extra = ["--scope", scope] if scope else []
        args = self.team.args(action, "--task", "1", "--stage", stage, "--choice", choice, *extra)
        return models.execute(models.parse(args))

    def bind(self, stage="work", choice="writer-x@high"):
        proposal = self.policy("plan", stage, choice)
        pin = proposal["scopeSha256"]
        self.assertEqual(control.digest(control.encode(proposal["scope"])), pin)
        self.assertEqual(self.policy("apply", stage, choice, pin), {"status": "applied"})
        self.assertEqual(self.policy("outcome", scope=pin), {"status": "applied"})
        return proposal["scope"]

    def release(self):
        self.assertEqual(self.team.cli("audit")["rows"], [])
        self.assertFalse(self.starts or self.tickets or self.sent)
        self.team.click("approve")
        with patch.object(time, "sleep", return_value=None):
            return self.team.cli("run", "--steps", 20)

    def test_role_uses_only_the_matching_effort_even_after_a_review_return(self):
        work = self.bind()
        self.assertEqual((work["currentRole"], work["currentSlot"], work["slots"]), ("writers", 2, [3]))
        self.assertEqual(self.bind("review", "critic")["slots"], [4])
        report = self.release()
        self.assertEqual((report["status"], report["completed"], report["returns"]), ("done", 1, 1))
        self.assertEqual(self.starts, [3, 4])
        self.assertEqual(list(self.sent.values()), [(3, "Work #1 A1"), (4, "Review #1 A1"),
                                                   (3, "Work #1 A2"), (4, "Review #1 A2")])
        rows = self.team.cli("audit")["rows"]
        self.assertEqual([r["result"] for r in rows if r["op"] == "send"], [1, 0, 1, 1])
        self.assertTrue(all(r["state"] == "confirmed" for r in rows))
        with self.assertRaisesRegex(control.Refused, "draft_required"):
            self.policy("plan", choice="writer-x@medium")

    def test_effort_drift_before_send_does_not_fall_back_to_the_original_assignee(self):
        self.bind()
        self.drift = True
        self.assertEqual(self.release()["status"], "blocked")
        self.assertEqual(self.starts, [3])
        self.assertFalse(self.tickets or self.sent)
        rows = self.team.cli("audit")["rows"]
        self.assertEqual([(r["id"], r["state"]) for r in rows],
                         [("start-3", "confirmed"), ("work-1-1", "refused")])

    def test_explicit_lead_as_author_can_only_keep_its_own_model(self):
        self.team.click("open", "1")
        self.team.click("assign", "1")
        self.team.click("home")
        other = self.policy("plan")
        self.assertEqual(other["scope"]["slots"], [3])
        self.assertEqual(self.policy("apply", scope=other["scopeSha256"]), {"status": "refused"})
        work = self.bind("work", "planner")
        self.assertEqual((work["currentRole"], work["currentSlot"], work["slots"]), (None, 1, [1]))
        self.assertEqual(self.release()["status"], "done")
        self.assertEqual(self.starts, [1, 4])
        self.assertEqual(list(self.sent.values()), [(1, "Work #1 A1"), (4, "Review #1 A1"),
                                                   (1, "Work #1 A2"), (4, "Review #1 A2")])

    def test_new_restriction_invalidates_old_approval_and_rejects_outside_assignment(self):
        approval = self.team.offer()
        self.bind()
        self.assertEqual(self.team.cli("command", "--id", "approve", "--offer", approval), {"status": "stale"})
        self.team.click("open", "1")
        self.team.click("settings")
        self.team.click("routing")
        page = self.team.cli("view")
        self.assertIn({"label": "Eligible model slots", "value": "Work 3"}, page["view"]["rows"])
        reply = self.team.cli("command", "--id", "assign", "--value", "2", "--offer", page["offer"])
        self.assertEqual(reply, {"status": "refused"})
        self.assertEqual(self.team.cli("run")["status"], "draft")
        self.assertFalse(self.starts or self.tickets or self.sent)

    def test_unmatched_choice_and_edited_draft_never_apply_a_stale_route(self):
        self.assertEqual(self.policy("plan", choice="writer-x")["scope"]["slots"], [2, 3])
        for choice in ("writer-x@low", "unlisted"):
            with self.assertRaisesRegex(control.Refused, "no_matching_slots"):
                self.policy("plan", choice=choice)
        # A real match on the wrong role remains ineligible in the guest.
        opts = ["--task", 1, "--stage", "work", "--choice", "planner", "--choice", "critic"]
        others = models.execute(models.parse(self.team.args("plan", *opts)))
        self.assertEqual(others["scope"]["slots"], [1, 4])
        pin = others["scopeSha256"]
        answer = models.execute(models.parse(self.team.args("apply", *opts, "--scope", pin)))
        self.assertEqual(answer, {"status": "refused"})
        self.assertEqual(self.policy("outcome", scope=pin), {"status": "refused"})
        old = self.policy("plan")["scopeSha256"]
        self.team.click("open", "1")
        self.team.click("edit", "Write the revised guide")
        self.team.click("home")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.policy("apply", scope=old)
        fresh = self.policy("plan")
        self.assertNotEqual(fresh["scopeSha256"], old)
        self.assertEqual(fresh["scope"]["currentSlot"], 2)
        self.assertEqual(self.team.cli("audit")["rows"], [])
        self.assertFalse(self.starts or self.tickets or self.sent)


if __name__ == "__main__":
    unittest.main()
