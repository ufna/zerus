"""Model the public CLI pages, including the native queue and journal fixtures."""

from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch
import uuid

import workroom_source as source


FIXTURES = Path(__file__).resolve().parents[2] / "crates/team-plan/fixtures"


def _doc(team, key, stage="todo", total=1):
    prefix = sha256(f"{team['project']}\n{key}".encode()).hexdigest() + ":"
    log = [dict(id=prefix + str(n), at=100 + n // 2, kind="comment" if n else "created",
                actor={"kind": "person"}, text="A comment.") for n in range(total)]
    return dict(uuid=key, project=team["project"], team=dict(team=team["id"], home=team["home"]),
                text="Count the lines.", stage=stage, writable=True, log=log, log_total=total,
                history_schema=1, history_revision="a" * 64, history_next=None)


class Source(unittest.TestCase):
    def setUp(self):
        groups = json.loads((FIXTURES / "cli-session-groups.json").read_text())
        self.status = groups["status"]
        self.team = self.status["team"]
        self.team["bundle"] = dict(roles=[dict(id="developer")])
        self.team_id = self.team["id"]
        self.queue = groups["queue"]["rows"]
        self.journal = json.loads((FIXTURES / "cli-journal.json").read_text())["rows"]
        self.first, self.second = (r["task"]["uuid"] for r in self.queue)
        self.old = str(uuid.uuid4())
        self.docs = {self.first: _doc(self.team, self.first),
                     self.second: _doc(self.team, self.second, "review"),
                     self.old: _doc(self.team, self.old, "done", 161)}
        del self.docs[self.old]["team"]
        self.entry = dict(seq=17, kind="add_task", actor=dict(kind="service"),
                          refs=["team:" + self.team_id, "task:" + self.old],
                          request_id=str(uuid.uuid4()), at_ms=1900000000000, text="old work")
        self.journal.append(self.entry)
        self.calls = []
        self.change = lambda args, reply: None
        mocked = patch.object(source, "_read", self.cli)
        mocked.start()
        self.addCleanup(mocked.stop)

    def cli(self, cli, *args):
        self.assertEqual(cli, "example")
        self.calls.append(args)
        if args[0] == "team":
            self.assertEqual(args[2:4], ("--team", self.team_id))
            if args[1] == "status":
                self.assertIn(args[4:], [(), ("--bundle",)])
                reply = deepcopy(self.status)
                reply["service_running"] = len(self.calls) == 1
                if "--bundle" not in args:
                    del reply["team"]["bundle"]
            else:
                self.assertIn(args[1], ("queue", "journal"))
                self.assertEqual(args[4], "--limit")
                limit = int(args[5])
                if len(args) > 6:
                    self.assertEqual(args[6], "--after")
                pos = int(args[7].removeprefix("t1.")) if len(args) > 6 else 0
                rows = getattr(self, args[1])[pos:pos + limit]
                reply = dict(ok=True, team=self.team_id, rows=deepcopy(rows),
                             next=f"t1.{pos + limit}" if len(rows) == limit else None)
        else:
            self.assertEqual(args[:2], ("task", "get"))
            self.assertEqual(args[3:9], ("--project", self.team["project"], "--history-limit",
                                          "80", "--attachments", "metadata"))
            task = deepcopy(self.docs[args[2]])
            log = task["log"]
            end = len(log)
            if len(args) > 9:
                self.assertEqual(args[9], "--history-before")
                end = [e["id"] for e in log].index(args[10])
            task["log"] = log[max(0, end - 80):end]
            task["history_next"] = task["log"][0]["id"] if end > 80 else None
            reply = dict(project=dict(id=self.team["project"]), task=task)
        self.change(args, reply)
        return reply

    def capture(self, history=()):
        return source.capture("example", self.team_id, history=history)

    def park(self):
        self.team["status"] = "paused"
        pin = dict(node=1, task=self.queue[0]["task"], deps=[], history_revision="a" * 64)
        self.status["queue_transfer"] = dict(transfer=str(uuid.uuid4()), revision=self.team["revision"],
                                             program="b" * 64, items=[pin])

    def test_paged_read_keeps_order_and_all_metadata(self):
        self.team["status"] = "paused"
        self.docs[self.old]["log"][80].update(kind="report", text="/stop",
                                                reported_attempt=str(uuid.uuid4()), report_applied=False)
        with patch.dict(source._PAGES, queue=(1, 32), journal=(4, 512)):
            result = self.capture((self.old,))
        self.assertEqual(result, dict(hold=None, snapshot=dict(
            team_id=self.team_id, project=self.team["project"], team=self.team, roster=self.status["members"],
            journal=self.journal, queue=self.queue, tasks=list(self.docs.values()))))
        self.assertEqual(sum(a[1] == "queue" for a in self.calls), 3)  # includes the final empty page
        self.assertEqual(sum(a[1] == "journal" for a in self.calls), 5)
        self.assertEqual(sum("--history-before" in a for a in self.calls), 2)
        self.assertEqual(self.calls[0], self.calls[-1])
        self.assertEqual(self.capture(None), result)
        self.assertEqual(len(self.capture()["snapshot"]["tasks"]), 2)

    def test_terminal_team_discovery_and_still_linked_released_tasks(self):
        self.entry["kind"] = "add_reviewed_task"
        self.journal.append(dict(self.entry, seq=18, request_id=str(uuid.uuid4())))  # one document
        del self.docs[self.first]["team"]
        for state in ("stopped", "archived"):
            self.team["status"] = state
            self.assertEqual(self.capture(None)["snapshot"]["tasks"], list(self.docs.values()))
        self.park()
        with self.assertRaises(ValueError):
            self.capture()
        self.team["status"] = "archived"
        with self.assertRaises(ValueError):
            self.capture()

    def test_archived_queue_can_be_empty(self):
        self.team["status"] = "archived"
        self.queue.clear()
        self.status["counts"]["nodes"].update(pending=0, reported=0)
        for task in self.docs.values():
            task.update(stage="done")
            task.pop("team", None)
        self.assertEqual(self.capture()["snapshot"]["tasks"], [])
        self.assertEqual(self.capture(None)["snapshot"]["tasks"], list(self.docs.values()))
        del self.docs[self.old]
        with self.assertRaises(ValueError):
            self.capture(None)

    def test_reservation_and_discard_even_if_history_is_lost(self):
        self.assertIsNone(self.capture()["hold"])
        self.park()
        hold = self.status["queue_transfer"]
        self.assertEqual(self.capture()["hold"], hold)
        self.docs[self.first]["history_revision"] = "c" * 64
        with self.assertRaises(ValueError):
            self.capture()
        self.docs.clear()
        self.calls.clear()
        self.assertEqual(source.current_hold("example", self.team_id), hold)
        self.assertEqual(self.calls, [("team", "status", "--team", self.team_id)])
        self.team["id"] = str(uuid.uuid4())
        with self.assertRaises(ValueError):
            source.current_hold("example", self.team_id)

    def test_only_exact_structured_intake_can_replace_a_cleared_marker(self):
        self.entry["text"] = "team:" + self.team_id + " task:" + self.old
        refs = self.entry["refs"]
        for change in (dict(kind="comment"), dict(refs=[]), dict(refs=[refs[0], refs[1] + "1"]),
                       dict(refs=[refs[0], "task:" + self.first]), dict(refs=refs + [refs[1]]),
                       dict(refs=["team:" + str(uuid.uuid4()), refs[1]])):
            with self.subTest(change=change), patch.dict(self.entry, change), self.assertRaises(ValueError):
                self.capture((self.old,))
        for change in (dict(team_invalid=True), dict(stage="review"),
                       dict(team=dict(team=self.team_id, home=str(uuid.uuid4())))):
            with self.subTest(change=change), patch.dict(self.docs[self.old], change), self.assertRaises(ValueError):
                self.capture(None)

    def test_missing_duplicate_or_changed_pages(self):
        cases = [
            ("status", lambda r: r["team"].update(revision=987) if len(self.calls) > 1 else None),
            ("queue", lambda r: r.update(team=str(uuid.uuid4()))),
            ("queue", lambda r: r["rows"].pop()),
            ("queue", lambda r: r["rows"][1].update(id=1)),
            ("queue", lambda r: r["rows"][1].update(task=r["rows"][0]["task"])),
            ("journal", lambda r: r["rows"][1].update(seq=1)),
            ("journal", lambda r: r["rows"][1].update(request_id=r["rows"][0]["request_id"])),
            ("get", lambda r: r["project"].update(id="other")),
            ("get", lambda r: r["task"].update(uuid=self.first)),
            ("get", lambda r: r["task"].update(history_revision="f" * 64)),
            ("get", lambda r: r["task"].update(history_next=None)),
            ("get", lambda r: r["task"].update(log_total=160)),
            ("get", lambda r: r["task"]["log"][-1].update(id=self.docs[self.old]["log"][81]["id"])),
            ("get", lambda r: r["task"]["log"][-1].update(at=1000)),
        ]
        for command, mutation in cases:
            self.calls.clear()
            def change(args, reply):
                if args[1] == command and (command != "get" or "--history-before" in args):
                    mutation(reply)
            self.change = change
            with self.subTest(command=command, mutation=mutation), self.assertRaises(ValueError):
                self.capture(None)

    def test_limits_and_duplicate_selection(self):
        for history in ((self.first,), (self.old, self.old), ("--other",)):
            with self.assertRaises(ValueError):
                self.capture(history)
        with patch.dict(source._PAGES, journal=(4, 16)), self.assertRaises(ValueError):
            self.capture()
        with patch.dict(source._PAGES, journal=(4, 512)), self.assertRaises(ValueError):
            self.change = lambda args, reply: reply.update(next=None) if args[1] == "journal" else None
            self.capture()
        self.change = lambda args, reply: None
        with patch.dict(self.docs[self.old], log_total=321), self.assertRaises(ValueError):
            self.capture(None)
        self.docs[self.first]["text"] = "a" * (449 * 1024)
        with self.assertRaisesRegex(ValueError, "450 KiB"):
            self.capture()


class Reader(unittest.TestCase):
    def test_owner_write_unknown_retains_original_request(self):
        from workroom_transfer import Owner

        team = str(uuid.uuid4())
        owner = Owner("example", team, None)
        body = dict(team=team, request_id=str(uuid.uuid4()), expected_revision=9)
        def result(code, payload):
            return subprocess.CompletedProcess([], code, json.dumps(payload).encode(), b"")
        for outcome in (subprocess.TimeoutExpired("example", 30),
                        result(1, dict(ok=False, error=dict(code="storage_failed"))),
                        result(0, dict(ok=True, team=team, revision=11)), result(1, {}),
                        subprocess.CompletedProcess([], 0, b"bad", b"")):
            with patch.object(subprocess, "run", side_effect=[outcome, result(0, dict(ok=True, team=team, revision=10))]) as run:
                with self.assertRaisesRegex(ValueError, "outcome unknown"):
                    owner.park(body)
                owner.park(body)
                self.assertEqual(run.call_args_list[0], run.call_args_list[1])
        with patch.object(subprocess, "run", return_value=result(1, dict(ok=False, error=dict(code="not_allowed")))):
            with self.assertRaisesRegex(ValueError, "refused .*not_allowed"):
                owner.reclaim(body)

    def test_cli_boundary(self):
        self.assertEqual(source._read(sys.executable, "-c", "import sys,json; print(json.dumps(sys.argv[1:]))"),
                         ["--json"])
        for program in ("print('{\"same\":1,\"same\":2}')", "print(' ' * 1048576 + '{}')", "exit(1)"):
            with self.assertRaises(ValueError):
                source._read(sys.executable, "-c", program)


if __name__ == "__main__":
    unittest.main()
