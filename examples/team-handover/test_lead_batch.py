"""Foreground lead scheduling over native-shaped snapshots and an exact receipt map."""

from contextlib import redirect_stdout
from copy import deepcopy
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

from test_lead_offer import example, task

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import lead_batch as batch


class LeadBatch(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name) / "batch"
        self.status, self.queue = example()
        self.team = self.status["team"]
        self.rows = self.queue["rows"]
        self.members = self.status["members"]
        self.caller = dict(machine_id=self.team["home"], run_id="lead-run", conversation_id="chat",
                           person_request=None, identity_source="process")
        self.attempts, self.checks, self.receipts, self.tasks = [], [], {}, {}
        self.lost = self.stale = False
        self.enterContext(patch.object(batch.native, "_cli", side_effect=self.cli))
        self.real_selector = batch.lead_selector._run
        self.selector = self.enterContext(patch.object(batch.lead_selector, "_run", side_effect=self.choose))

    def choose(self, offer, path, digest):
        self.assertEqual(set(offer), {"ready", "members"})
        index = 0 if digest == "a"*64 else -1
        return dict(node=offer["ready"][index], member=offer["members"][index])

    def cli(self, *args, request=None):
        if args == ("self",):
            return self.caller.copy()
        if args[:2] == ("task", "get"):
            self.assertEqual(args[3:], ("--project", self.team["project"], "--history-limit", "1",
                                        "--attachments", "metadata"))
            return dict(project=dict(id=self.team["project"]), task=self.tasks[args[2]])
        if args == ("team", "status", "--team", self.team["id"], "--bundle"):
            return deepcopy(self.status)
        if args == ("team", "queue", "--team", self.team["id"], "--limit", "33"):
            return deepcopy(self.queue)
        if args == ("team", "route", "--session-only", "--check"):
            self.checks.append(request)
            saved, receipt = self.receipts[request["request_id"]]
            if saved != request:
                raise ValueError("Changed request")
            return receipt
        self.assertEqual(args, ("team", "route", "--session-only"))
        self.assertEqual(batch.read(self.root / f"issued-{len(self.attempts)}")["route"], request)
        self.assertNotIn(request["request_id"], self.receipts)
        self.assertEqual(request["expected_revision"], self.team["revision"])
        self.attempts.append(request)
        self.team["revision"] += 1
        if self.stale:
            self.stale = False
            return dict(ok=False, error=dict(code="stale_revision"))
        node, = [r for r in self.rows if r["id"] == request["node"]]
        member, = [r for r in self.members if r["id"] == request["assignee"]]
        self.assertEqual(member["open_work"], 0)
        member["open_work"] += 1
        node.update(assignee=member["id"], state="pending", role=request["role"])
        receipt = dict(ok=True, actor=self.status["actor"], team=self.team["id"], revision=self.team["revision"])
        self.receipts[request["request_id"]] = (request, receipt)
        if self.lost:
            self.lost = False
            raise TimeoutError()
        return receipt

    def inputs(self):
        for node in self.rows:
            key = node["task"]["uuid"]
            self.tasks[key] = dict(uuid=key, project=self.team["project"], stage="todo", cancelled_at=None,
                                   team=dict(team=self.team["id"], home=self.team["home"]), writable=True)
        return list(reversed(self.tasks))

    def start(self):
        batch.start(self.root, self.team["id"], self.inputs())

    def advance(self, policy="a", **kwargs):
        return batch.operate(self.root, "resume", Path("/selector"), policy * 64, **kwargs)

    def test_foreground_cli_runs_checks_switches_and_releases(self):
        def invoke(action, *args):
            output = io.StringIO()
            argv = ["lead_batch.py", action, str(self.root), *args]
            with patch.object(sys, "argv", argv), redirect_stdout(output):
                self.assertEqual(batch.main(), 0)
            return json.loads(output.getvalue())

        one, two = self.inputs()
        paused = invoke("run", "--team", self.team["id"], "--task", one, "--task", two,
                        "--policy", "/first", "--sha256", "a" * 64, "--limit", "1")
        self.assertEqual(paused["state"], "paused")
        self.assertEqual(invoke("check"), paused)
        placed = invoke("resume", "--policy", "/second", "--sha256", "b" * 64)
        self.assertEqual(placed["state"], "placed")
        self.assertEqual([r["policy"] for r in placed["routed"]], ["a" * 64, "b" * 64])
        self.assertEqual(invoke("release")["state"], "released")
        self.assertEqual(len(self.attempts), 2)

    def test_reorder_during_selection_requires_a_new_offer_before_issue(self):
        self.start()

        def changed(offer, path, digest):
            if self.selector.call_count == 1:
                self.rows.reverse()
                self.team["revision"] += 1
            return self.choose(offer, path, digest)

        self.selector.side_effect = changed
        self.assertEqual(self.advance(limit=1)["state"], "paused")
        self.assertEqual(self.selector.call_count, 2)
        self.assertEqual([r["node"] for r in self.attempts], [1])

    def test_fill_both_slots_in_native_order_including_singleton(self):
        self.start()
        result = self.advance()
        self.assertEqual(result["state"], "placed")
        self.assertEqual([(r["node"], r["assignee"]) for r in result["routed"]], [(9, "m1"), (1, "m2")])
        self.assertEqual(self.advance("b"), result)
        self.assertEqual(len(self.attempts), 2)

    def test_swap_while_busy_and_hand_back_the_rest(self):
        self.rows.extend(task(self.rows[0], n) for n in (3, 4))
        self.start()
        self.rows.append(task(self.rows[0], 5))
        self.assertEqual(self.advance("b", limit=1)["state"], "paused")
        waiting = self.advance("a")
        self.assertEqual(waiting["state"], "waiting")
        self.assertEqual([(r["node"], r["assignee"]) for r in waiting["routed"]], [(4, "m2"), (9, "m1")])
        self.assertEqual(waiting["remaining"], [1, 3])
        released = batch.operate(self.root, "release")
        self.assertEqual(released["state"], "released")
        self.members[1]["open_work"] = 0
        self.assertEqual(self.advance("a"), released)
        self.assertEqual(len(self.attempts), 2)

    def test_poll_only_until_a_free_worker_and_do_not_answer_for_it(self):
        self.members[1]["open_work"] = self.members[2]["open_work"] = 1
        self.start()
        self.assertEqual(self.advance()["state"], "waiting")
        self.selector.assert_not_called()
        with patch.object(batch.time, "sleep", side_effect=lambda n: self.members[2].update(open_work=0)):
            self.assertEqual(self.advance(wait=2, limit=1)["state"], "paused")
        self.assertEqual(self.attempts[0]["assignee"], "m2")

    def test_stale_replans_with_new_id_and_no_replay_after_lost_reply(self):
        self.start()
        self.stale = self.lost = True
        self.assertEqual(self.advance()["state"], "unknown")
        self.assertNotEqual(self.attempts[0]["request_id"], self.attempts[1]["request_id"])
        self.assertEqual(batch.operate(self.root, "check")["remaining"], [1])
        self.assertEqual(self.checks, [self.attempts[1]])
        self.assertEqual(self.advance("b")["state"], "placed")
        self.assertEqual(len(self.receipts), 2)

    def test_unknown_before_invocation_blocks_new_actions_and_handback(self):
        self.start()
        with patch.object(batch.native, "_submit", side_effect=TimeoutError()):
            self.assertEqual(self.advance()["state"], "unknown")
        for action in ("check", "release"):
            self.assertEqual(batch.operate(self.root, action)["state"], "unknown")
        self.assertEqual(self.advance("b")["state"], "unknown")
        self.assertFalse(self.attempts)
        self.assertFalse((self.root / "released").exists())

    def test_invalid_identity_hold_or_task_never_issues(self):
        self.start()
        for row, changes in (
            (self.caller, dict(person_request={}, identity_source="claimed", run_id="next", conversation_id="new")),
            (self.members[1]["session"], dict(session_id="run_id:replacement")),
            (self.rows[0], dict(hold=True, deps_editable=False, id=22, state="pending")),
            (self.team, dict(status="paused")),
            (next(iter(self.tasks.values())), dict(stage="backlog", cancelled_at=1, uuid=str(uuid.uuid4()))),
            (self.queue, dict(next="partial")),
        ):
            for field, value in changes.items():
                with self.subTest(field=field), patch.dict(row, {field: value}), self.assertRaises(ValueError):
                    self.advance()
        self.assertFalse(self.attempts)

    def test_competing_controller_is_refused_before_any_new_decision(self):
        self.start()
        with batch.locked(self.root), self.assertRaises(BlockingIOError):
            self.advance()
        self.assertFalse(self.attempts)

    @unittest.skipUnless(sys.platform == "linux" and any(
        os.environ.get(k) == "1" for k in ("ZERUS_LAB_BWRAP", "ZERUS_TEST_BWRAP")), "needs Bubblewrap")
    def test_real_selectors_while_tasks_and_cli_are_synthetic(self):
        self.start()
        from bridge import digest
        last = batch.lead_selector.POLICY
        first = last.with_name("first_ready.py")
        with patch.object(batch.lead_selector, "_run", self.real_selector):
            for policy in (last, first):
                result = batch.operate(self.root, "resume", policy, digest(policy.read_bytes()), limit=1)
        self.assertEqual([r["node"] for r in result["routed"]], [1, 9])
