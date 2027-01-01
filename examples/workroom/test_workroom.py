"""Contract tests with ordinary Python and synthetic session receipts."""

import copy
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

import workroom as w


PAGE = dict(surface="page", selection=None)


class LostReply(Exception):
    pass


class FakePort:
    """The owner keeps its own copy even if the worker vanishes."""

    def __init__(self):
        self.targets = [f"{i:032x}" for i in range(1, 4)]
        self.sessions = [f"{i:032x}" for i in range(11, 14)]
        self.calls = []
        self.requests = {}
        self.replies = {}
        self.votes = {}
        self.delayed = set()
        self.fail_before = self.fail_after = None
        self.cost = 0
        self.effect_count = 0

    def __call__(self, request):
        self.calls.append(copy.deepcopy(request))
        self.cost += 1
        assert self.cost <= 4
        if request["op"] == "targets":
            return {"targets": self.targets.copy()}
        if request["op"] == "receipt":
            original = request["request"]
            key = original["id"]
            if key not in self.requests:
                return {"status": "absent"}
            assert self.requests[key] == original
            return self.replies[key].copy()
        self.effect_count += 1
        assert self.effect_count == 1
        key = request["id"]
        assert key not in self.requests, "Duplicate effect"
        if key == self.fail_before:
            raise LostReply
        self.requests[key] = request.copy()
        reply = {"status": "confirmed"}
        if request["op"] == "start":
            index = self.targets.index(request["target"])
            reply["session"] = self.sessions[index]
        else:
            assert request["op"] == "send" and request["session"] in self.sessions
            text = request["text"]
            assert 0 < len(text.encode()) <= 256 and text.isprintable()
            assert not text.startswith(("!", "/"))
            if key not in self.delayed:
                reply["result"] = self.votes.get(key, 1)
        self.replies[key] = reply
        if key == self.fail_after:
            raise LostReply
        return reply.copy()


class TestWorkroom(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "checkpoint"
        self.owner = FakePort()

    def view(self, location=PAGE):
        return w.view(self.path, location)

    def form(self, action, value=None, location=PAGE):
        body = dict(location, request=uuid.uuid4().hex, revision=self.view(location)["revision"], id=action)
        if value is not None:
            body.update(value=value)
        return body

    def command(self, event, result="applied"):
        self.assertEqual(w.command(self.path, event), {"status": result})
        return event

    def perform(self, action, value=None, location=PAGE):
        return self.command(self.form(action, value, location))

    def step(self):
        self.owner.cost = self.owner.effect_count = 0
        return w.native_step(self.path, self.owner)

    def start(self, *assignments):
        for text in assignments:
            self.perform("add", text)
        self.perform("resume")
        for i in range(1, 4):
            self.step()
            self.assertEqual(list(self.owner.requests)[-1], f"start-{i}")

    def drive(self, limit=200):
        for i in range(limit):
            result = self.step()
            if result["idle"]:
                return result
        self.fail("No quiescent state")

    def test_shared_folder_and_read_only_final_pass(self):
        self.owner.votes["review-1-1"] = 0
        self.start("Write only OAK to oak.txt, no other files",
                   "Write only PINE to pine.txt, no other files",
                   "[1,2] Record both words")
        self.command(self.form("verify"), "refused")
        self.assertEqual(self.drive()["completed"], 3)
        for key in ["work-1-1", "work-1-2", "work-2-1"]:
            self.assertIn("Only edit this task's outputs. Never delete files.", self.owner.requests[key]["text"])
        self.assertIn("Other files belong here", self.owner.requests["review-1-1"]["text"])
        # A later write removed an output. Report the failure, do not
        # silently send the worker back to the shared folder.
        self.owner.votes["verify-1-3"] = 0
        before = len(self.owner.requests)
        ticket = self.perform("verify")
        self.command(ticket)
        self.command(self.form("add", "Do more work"), "refused")
        self.assertEqual(self.drive()["status"], "blocked")
        self.assertIn("Final check failed", str(self.view()["rows"]))
        self.assertIn("Prerequisite failed final check", str(self.view()["rows"]))
        self.assertIn("Rechecked", str(self.view()["rows"]))
        self.command(self.form("verify"), "refused")
        self.assertEqual(list(self.owner.requests)[before:], [f"verify-{n}-3" for n in (1, 2, 3)])
        for request in list(self.owner.requests.values())[before:]:
            self.assertEqual(request["session"], self.owner.sessions[2])
            self.assertIn("again now read only", request["text"])
        self.perform("add", "[3] Publish both")
        self.perform("resume")
        self.assertEqual(self.step()["status"], "blocked")
        self.assertNotIn("work-4-1", self.owner.requests)

    def test_recheck_uses_unique_receipts_across_batches_and_lost_replies(self):
        self.start("Write OAK")
        self.drive()
        self.perform("verify")
        with closing(sqlite3.connect(self.path)) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 2)
        self.owner.fail_after = "verify-1-1"
        with self.assertRaises(LostReply):
            self.step()
        self.assertEqual(self.drive()["status"], "done")
        self.command(self.form("verify"), "refused")
        self.perform("add", "Write PINE")
        self.perform("resume")
        self.drive()
        self.perform("verify")
        self.perform("pause")
        self.assertEqual(self.step()["status"], "paused")
        self.perform("resume")
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual([k for k in self.owner.requests if k.startswith("verify-")],
                         ["verify-1-1", "verify-1-2", "verify-2-2"])

    def test_final_pass_budget_accounts_for_starts_and_previous_messages(self):
        self.start(*(["é" * 60] * 42))
        self.assertEqual(self.drive()["completed"], 42)
        self.command(self.form("verify"), "refused")
        self.assertIn("Not enough operations", str(self.view()["rows"]))
        self.assertEqual(self.step()["completed"], 42)
        self.assertEqual(len(self.owner.requests), 87)

    def test_final_pass_with_maximum_input_bytes_and_one_correction(self):
        self.owner.votes["review-41-1"] = 0
        self.start(*(["é" * 60] * 41))
        self.assertEqual(self.drive()["completed"], 41)
        self.perform("verify")
        self.assertEqual(self.drive()["completed"], 41)
        self.assertEqual(len(self.owner.requests), 128)

    def test_graph_review_correction_and_gate(self):
        self.owner.votes["review-1-1"] = 0
        task = "Write the installation note to setup.md"
        self.start(task, "Write examples to guide.md", "[1,2] Link the two pages")
        self.assertEqual(self.view()["graph"][-1]["after"], ["task-1", "task-2"])
        result = self.drive()
        self.assertEqual(result["status"], "done")
        self.assertEqual(result["completed"], 3)
        self.assertEqual(result["returns"], 1)
        self.assertEqual(result["pending"], [])
        self.assertEqual(len(self.owner.requests), 11)
        for key in ["work-1-1", "work-1-2", "review-1-1", "review-1-2"]:
            effect = self.owner.requests[key]
            self.assertIn(task, effect["text"])
            member = 0 if key.startswith("work") else 2
            self.assertEqual(effect["session"], self.owner.sessions[member])
        self.assertIn("Correct", self.owner.requests["work-1-2"]["text"])
        order = list(self.owner.requests)
        for dep in ["review-1-2", "review-2-1"]:
            self.assertLess(order.index(dep), order.index("work-3-1"))
        self.assertIn("Accepted after correction", str(self.view()["rows"]))
        self.assertEqual(self.step(), result)
        self.perform("add", "Add credits")
        self.assertEqual(self.step()["status"], "paused")
        self.assertEqual(len(self.owner.requests), 11)

    def test_dependency_preview_cancel_and_atomic_save(self):
        for task in ("Draft the note", "Find examples", "Publish"):
            self.perform("add", task)
        self.perform("order")
        original = self.view()["graph"]
        self.perform("dependencies")
        self.perform("choose-3")
        old = self.form("require-2")
        event = self.perform("require-1")
        self.command(event)
        self.command(old, "stale")
        self.command(self.form("require-1"), "refused")
        self.command(self.form("require-2", "1"), "refused")
        self.perform("require-2")
        self.assertEqual(self.view()["graph"][-1]["after"], ["task-1", "task-2"])
        self.command(self.form("resume"), "refused")
        self.command(self.form("edit", "3 Replace"), "refused")
        self.command(self.form("add", "Finish"), "refused")
        self.assertTrue(self.step()["idle"])
        self.assertEqual(self.owner.calls, [])
        self.perform("cancel-links")
        self.assertEqual(self.view()["graph"], original)
        self.command(event)  # A retry cannot reopen the cancelled draft.
        self.assertNotIn("links", self.board())
        self.perform("dependencies")
        self.perform("choose-3")
        self.perform("require-1")
        self.perform("require-2")
        save = self.form("save-links")
        with patch.object(w, "_save", side_effect=LostReply):
            with self.assertRaises(LostReply):
                w.command(self.path, save)
        self.assertEqual(w.outcome(self.path, save), {"status": "absent"})
        self.assertEqual(self.board()["tasks"][2]["needs"], [])
        self.assertEqual(self.board()["links"]["needs"], [1, 2])
        self.command(save)
        self.command(save)
        self.assertEqual(w.outcome(self.path, save), {"status": "applied"})
        self.assertEqual(self.view()["graph"][-1]["after"], ["task-1", "task-2"])
        self.perform("resume")
        self.assertEqual(self.drive()["completed"], 3)
        order = list(self.owner.requests)
        for prerequisite in ("review-1-1", "review-2-1"):
            self.assertLess(order.index(prerequisite), order.index("work-3-1"))
        self.perform("verify")
        self.assertEqual(self.drive()["completed"], 3)
        with w._reader(self.path) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 3)

    def board(self):
        with w._reader(self.path) as db:
            return w._load(db)

    def test_dependency_pages_bounds_and_off_page_preview(self):
        for n in range(1, 19):
            self.perform("add", ("[1,2] " if n == 17 else "") + f"Note {n}")
        self.perform("dependencies")
        self.command(self.form("choose-2"), "refused")  # Not on this page.
        self.perform("choose-17")
        for invalid in ("require-0", "require-1", "require-17", "require-18", "links-next",
                        "save-links", "choose-16", "require-9"):
            self.command(self.form(invalid), "refused")
        self.perform("require-13")
        self.perform("links-prev")
        self.assertEqual(len(self.view()["actions"]), 8)
        self.perform("require-9")
        self.command(self.form("require-10"), "refused")
        self.perform("links-prev")
        self.perform("links-prev")
        self.command(self.form("links-prev"), "refused")
        self.perform("drop-1")
        self.perform("require-3")
        self.perform("links-next")
        preview = self.view()
        self.assertLessEqual(len(preview["rows"]), 12)
        self.assertLessEqual(len(preview["actions"]), 8)
        self.assertEqual(preview["graph"][-1]["after"], ["task-2", "task-3", "task-9", "task-13"])
        self.perform("save-links")
        self.assertIn("After #2, #3, #9, #13  Note 17", str(self.view()["rows"]))
        self.assertEqual(self.board()["tasks"][16]["needs"], [2, 3, 9, 13])
        self.assertEqual(self.board()["page"], 2)

    def test_dependency_editor_with_active_and_blocked_tasks(self):
        self.owner.delayed.add("work-1-1")
        self.start("First", "[1] Second", "Third")
        self.command(self.form("dependencies"), "refused")
        self.step()
        self.perform("pause")
        self.command(self.form("dependencies"), "refused")
        self.owner.replies["work-1-1"]["result"] = 0
        self.assertTrue(self.step()["idle"])
        tab = dict(surface="tab", selection="f" * 32, member=self.owner.sessions[0])
        move = self.view(tab)["actions"][0]["id"]
        self.perform("dependencies")
        self.command(self.form("choose-1"), "refused")
        self.perform("choose-3")
        self.command(self.form("require-1"), "refused")  # Blocked predecessor.
        self.assertFalse(self.view(tab)["actions"])
        self.command(self.form(move, location=tab), "refused")
        self.perform("cancel-links")
        self.perform("dependencies")
        self.perform("choose-2")
        self.perform("drop-1")
        self.assertEqual(self.view()["graph"][-1]["after"], [])
        self.perform("save-links")
        self.assertTrue(self.view(tab)["actions"])
        self.perform("resume")
        self.assertEqual(self.drive()["completed"], 2)
        self.assertEqual(self.board()["tasks"][0]["state"], "blocked")
        self.assertNotIn("work-1-2", self.owner.requests)

    def test_dependency_buttons_build_thirty_task_chain(self):
        for n in range(1, 31):
            self.perform("add", f"Prepare note {n}")
            if n == 1:
                continue
            self.perform("dependencies")
            for _ in range(3):
                if f"choose-{n}" in {action["id"] for action in self.view()["actions"]}:
                    break
                self.perform("links-next")
            self.perform(f"choose-{n}")
            self.perform(f"require-{n - 1}")
            self.perform("save-links")
        # Newest first must still respect every link, including a correction
        # to an earlier note on a different page.
        self.perform("order")
        self.owner.votes["review-15-1"] = 0
        self.perform("resume")
        self.assertEqual(self.drive()["completed"], 30)
        requests = list(self.owner.requests)
        for n in range(1, 30):
            review = f"review-{n}-{2 if n == 15 else 1}"
            self.assertLess(requests.index(review), requests.index(f"work-{n + 1}-1"))
        self.perform("verify")
        self.assertEqual(self.drive()["completed"], 30)
        self.assertEqual(len(self.owner.requests), 95)

    def test_dependency_schema_fences_and_invalid_drafts(self):
        self.start("Make the note")
        self.drive()
        self.perform("verify")
        self.drive()
        self.perform("add", "Print the note")
        self.perform("dependencies")
        self.perform("choose-2")
        self.perform("require-1")
        board = self.board()
        with w._reader(self.path) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 3)
        for schema, data in [
                (2, board), (3, dict(board, running=True)),
                (3, dict(board, links=dict(task=2, needs=[], page=1))),
                *((3, dict(board, links=dict(task=2, needs=needs, page=0)))
                  for needs in ([1, 1], [True], [0], [2], [3]))]:
            with closing(sqlite3.connect(self.path)) as db, db:
                db.execute(f"PRAGMA user_version={schema}")
                db.execute("UPDATE board SET state=?", (json.dumps(data),))
            with self.assertRaises(ValueError):
                self.step()
            with self.assertRaises(ValueError):
                self.view()

    def test_explicit_begin_pause_pending_and_concurrent_workers(self):
        self.owner.delayed.add("work-1-1")
        self.perform("add", "Document options")
        self.perform("add", "Review dependencies")
        self.perform("add", "[2] Write migration steps")
        self.assertTrue(self.step()["idle"])
        self.assertEqual(self.owner.calls, [])
        self.perform("resume")
        self.step()
        self.perform("pause")
        self.assertTrue(self.step()["idle"])
        self.assertEqual(list(self.owner.requests), ["start-1"])
        self.perform("resume")
        self.step()
        self.step()
        self.assertEqual(self.step()["pending"], ["work-1-1"])
        self.step()
        self.assertIn("work-2-1", self.owner.requests)
        self.assertEqual(self.step()["completed"], 1)
        self.step()
        self.assertNotIn("work-3-1", self.owner.requests)
        self.perform("pause")
        self.assertFalse(self.step()["idle"])
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertTrue(self.step()["idle"])
        self.assertNotIn("review-1-1", self.owner.requests)
        self.perform("resume")
        self.assertEqual(self.drive()["completed"], 3)

    def test_change_priority_and_member_assignment(self):
        self.assertEqual(w.groups(self.path, {}), {"groups": []})
        self.assertFalse(self.path.exists())
        self.start("Write notes", "Collect links", "Organize images", "Add index")
        self.assertEqual(w.groups(self.path, {}), {"groups": []})
        self.step()
        self.step()
        self.step()
        groups = w.groups(self.path, {})
        self.assertEqual(groups["memberTabs"], 1)
        self.assertEqual([m["handle"] for m in groups["groups"][0]["members"]], self.owner.sessions)
        tab = dict(surface="tab", selection="f" * 32, member=self.owner.sessions[0])
        member = self.view(tab)
        self.assertIn("Worker A", member["title"])
        action = member["actions"][0]
        self.assertIn("#3", action["label"])
        command = self.form(action["id"], location=tab)
        self.command(dict(command, selection="d" * 32, request=uuid.uuid4().hex), "refused")
        self.command(dict(command, member=self.owner.sessions[1], request=uuid.uuid4().hex), "refused")
        self.assertFalse(self.view(dict(surface="tab", selection=tab["selection"]))["actions"])
        self.command(command)
        self.perform("edit", "3 [1] Arrange images")
        self.perform("order")
        self.assertIn("Newest first", str(self.view()))
        self.command(dict(command, request=uuid.uuid4().hex), "stale")
        self.assertEqual(self.drive()["completed"], 4)
        ids = list(self.owner.requests)
        self.assertLess(ids.index("work-4-1"), ids.index("work-3-1"))
        self.assertEqual(self.owner.requests["work-3-1"]["session"], self.owner.sessions[1])
        self.assertIn("Arrange images", self.owner.requests["review-3-1"]["text"])
        self.assertEqual(w.groups(self.path, {}), groups)

    def test_lost_start_and_send_receipts_never_replay(self):
        self.perform("add", "Open a change request")
        self.perform("resume")
        self.owner.fail_after = "start-1"
        with self.assertRaises(LostReply):
            self.step()
        self.owner.replies["start-1"] = {"status": "unknown"}
        self.assertEqual(self.step()["pending"], ["start-1"])
        self.assertEqual(self.step()["pending"], ["start-1"])
        self.owner.replies["start-1"] = {"status": "confirmed", "session": self.owner.sessions[0]}
        self.step()
        self.step()
        self.owner.fail_after = "work-1-1"
        with self.assertRaises(LostReply):
            self.step()
        self.owner.replies["work-1-1"] = {"status": "confirmed"}
        self.assertEqual(self.step()["completed"], 0)
        self.assertNotIn("review-1-1", self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual(len(self.owner.requests), 5)

    def test_activity_stays_with_each_pending_send_and_never_completes_it(self):
        self.assertEqual(w.API["session.activity"], 1)
        self.owner.delayed.update(["work-1-1", "work-2-1", "review-1-1"])
        self.start("Write notes", "Collect links")
        self.step()
        waiting = self.step()
        self.assertEqual(waiting["pending"], ["work-1-1", "work-2-1"])
        original = self.view()
        first, second = (self.owner.replies[key] for key in waiting["pending"])
        sample = dict(state="exited", since=1, sampled=1000)
        with patch.object(w.time, "time", return_value=1120) as clock:
            first["activity"] = sample
            second["activity"] = dict(sample, state="needs_attention")
            self.assertEqual(self.step(), waiting)
            self.assertEqual((self.owner.cost, self.owner.effect_count), (2, 0))
            seen = self.view()
            self.assertIn("Session exited", seen["rows"][-2]["label"])
            self.assertIn("Session needs attention", seen["rows"][-1]["label"])
            self.assertEqual(seen["graph"], original["graph"])
            self.assertEqual(seen["actions"], original["actions"])
            self.assertEqual(w.groups(self.path, {}), {"groups": []})
            clock.return_value = 1121
            self.assertEqual(self.view(), original)
            clock.return_value = 1120
            del second["activity"]
            for invalid in (None, {}, "idle", dict(sample, state=[]), dict(sample, state="done"),
                            dict(sample, since=True), dict(sample, sampled=1000.0), dict(sample, since=1001),
                            dict(sample, sampled=999), dict(sample, sampled=1121), dict(sample, message="private")):
                first["activity"] = invalid
                self.assertEqual(self.step(), waiting)
                self.assertEqual(self.view(), original)
            first["activity"] = dict(sample, state="working")
            self.assertEqual(self.step(), waiting)
            self.assertIn("Session working", str(self.view()))
            first["result"] = 1
            self.assertEqual(self.step()["pending"], ["work-2-1", "review-1-1"])
            self.assertNotIn("Session working", str(self.view()))
            check = self.owner.replies["review-1-1"]
            check["activity"] = dict(sample, state="idle")
            second["activity"] = dict(sample, state="unreadable")
            self.step()
            self.assertIn("Reviewer idle", self.view()["rows"][-2]["label"])
            self.assertIn("Session activity unavailable", self.view()["rows"][-1]["label"])
            check["result"] = 1
            second["status"] = "refused"
            stopped = self.step()
            self.assertEqual((stopped["status"], stopped["completed"], stopped["pending"]), ("blocked", 1, []))
            self.assertNotIn("Reviewer idle", str(self.view()))
            self.assertNotIn("Session activity unavailable", str(self.view()))

    def test_crash_before_send_no_new_or_replacement_request(self):
        self.start("Use existing report", "Compile findings")
        self.owner.fail_before = "work-1-1"
        with self.assertRaises(LostReply):
            self.step()
        self.owner.fail_before = None
        for _ in range(4):
            result = self.step()
            self.assertEqual(result["status"], "blocked")
            self.assertEqual(result["pending"], ["work-1-1"])
            self.assertFalse(result["idle"])
        self.assertIn("Missing receipt", str(self.view()))
        self.assertEqual(len(self.owner.requests), 3)
        self.assertEqual(sum(r["op"] == "send" for r in self.owner.calls), 1)

    def test_refusal_and_bad_roster(self):
        self.owner.delayed.add("work-1-1")
        self.start("Test session")
        self.step()
        self.owner.replies["work-1-1"] = {"status": "refused", "reason": "session"}
        self.assertEqual(self.step()["status"], "blocked")
        self.assertEqual(len(self.owner.requests), 4)
        self.assertIn("Operator refused", str(self.view()))

    def test_duplicate_target_never_starts(self):
        self.owner.targets[1] = self.owner.targets[0]
        self.perform("add", "Check entries")
        self.perform("resume")
        self.assertEqual(self.step()["status"], "blocked")
        self.assertFalse(self.owner.requests)

    def test_invalid_vote_never_unlocks_dependency(self):
        for key, vote in (("work-1-1", 0), ("work-1-1", 14), ("review-1-1", -1),
                          ("review-1-1", True), ("review-1-1", 2**32 - 1), ("review-1-1", 0)):
            with self.subTest(key=key, vote=vote):
                self.path = self.path.with_name(uuid.uuid4().hex)
                self.owner = FakePort()
                self.owner.votes.update({key: vote, "review-1-2": 0})
                self.start("Create the invoice", "[1] Add receipt")
                result = self.drive()
                self.assertEqual(result["status"], "blocked")
                self.assertEqual(result["completed"], 0)
                self.assertNotIn("work-2-1", self.owner.requests)
                self.assertNotIn("work-1-3", self.owner.requests)

    def test_command_atomicity_replay_and_selection(self):
        event = self.form("add", "Write instructions")
        lookup = dict(request=event["request"])
        with patch.object(w, "_change", side_effect=LostReply):
            with self.assertRaises(LostReply):
                w.command(self.path, event)
        self.assertEqual(w.outcome(self.path, lookup), {"status": "absent"})
        self.command(event)
        self.command(event)
        self.command(dict(event, value="Other"), "refused")
        self.command(dict(event, request=uuid.uuid4().hex), "stale")
        self.command(self.form("resume", location=dict(surface="tab", selection="f" * 32)), "refused")
        self.assertEqual(w.outcome(self.path, lookup), {"status": "applied"})
        self.assertEqual(self.step()["total"], 1)
        self.path.unlink()
        self.assertEqual(w.outcome(self.path, lookup), {"status": "unknown"})
        with self.assertRaises(ValueError):
            self.view()
        with self.assertRaises(ValueError):
            self.step()

    def test_hard_exit_around_command_commit(self):
        script = """
import json, os, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import workroom
def leave_before_commit(db, board):
    save(db, board)
    os._exit(79)
save = workroom._save
if sys.argv[3] == 'before':
    workroom._save = leave_before_commit
workroom.command(Path(sys.argv[2]), json.loads(sys.argv[4]))
os._exit(80)
"""
        for moment, code, status, count in (("before", 79, "absent", 0), ("after", 80, "applied", 1)):
            event = self.form("add", "Verify the changes")
            result = subprocess.run([sys.executable, "-IB", "-c", script,
                                     str(Path(w.__file__).resolve().parent), self.path,
                                     moment, json.dumps(event)], timeout=10)
            self.assertEqual(result.returncode, code)
            self.assertEqual(w.outcome(self.path, {"request": event["request"]}), {"status": status})
            self.assertEqual(self.step()["total"], count)

    def test_hard_exit_after_operator_admission(self):
        self.start("Write release notes")
        # A separate sink stores the exact operator request before the child
        # exits without returning a receipt to the interrupted module.
        script = """
import json, os, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import workroom
def call(request):
    if request["op"] == "receipt":
        return {"status": "absent"}
    Path(sys.argv[3]).write_text(json.dumps(request))
    os._exit(81)
workroom.native_step(Path(sys.argv[2]), call)
"""
        sink = self.path.with_name("operator")
        result = subprocess.run([sys.executable, "-IB", "-c", script,
                                 str(Path(w.__file__).resolve().parent), self.path, sink], timeout=10)
        self.assertEqual(result.returncode, 81)
        original = json.loads(sink.read_text())
        self.assertEqual(original["id"], "work-1-1")
        self.owner.requests["work-1-1"] = original
        self.owner.replies["work-1-1"] = {"status": "unknown"}
        self.assertEqual(self.step()["pending"], ["work-1-1"])
        self.owner.replies["work-1-1"] = {"status": "confirmed", "result": 1}
        self.assertEqual(self.drive()["status"], "done")
        self.assertEqual([r["id"] for r in self.owner.calls if r["op"] == "send"], ["review-1-1"])

    def test_task_validation_and_bounds(self):
        for malformed in ("", " ", " content", "tail ", "a\tb", "x\u202e", "x" * 97,
                          "é" * 61, "[1] Self", "[2] Future", "[01] Invalid", "[] Empty"):
            self.command(self.form("add", malformed), "refused")
        self.perform("add", "é" * 60)
        self.command(self.form("add", "[1,1] Duplicated"), "refused")
        for n in range(2, 65):
            self.perform("add", f"[{n-1}] " + "é" * 60)
        self.command(self.form("add", "Excess"), "refused")
        self.command(self.form("edit", "1 [2] Cycle"), "refused")
        page = self.view()
        self.assertLess(len(json.dumps(page).encode()), 65536)
        self.assertLessEqual(len(page["rows"]), 12)
        self.assertEqual(len(page["graph"]), 8)
        self.assertFalse(page["graph"][0]["after"])
        self.assertIn("After #56", str(page["rows"]))
        self.perform("prev")
        self.assertEqual(self.view()["graph"][-1]["id"], "task-56")
        self.perform("next")
        self.owner.votes["review-64-1"] = 0
        self.perform("resume")
        self.step()
        self.step()
        self.step()
        self.step()
        self.command(self.form("edit", "1 Rewrite"), "refused")
        self.assertEqual(self.drive()["completed"], 64)
        self.assertTrue(all(len(r["text"].encode()) <= 256
                            for r in self.owner.requests.values() if r["op"] == "send"))
        self.assertLess(sum(p.stat().st_size for p in self.path.parent.iterdir()), 16 * 1024**2)


if __name__ == "__main__":
    unittest.main()
