"""Use the real WhiteWh worker and isolated Git worktrees with a scripted session owner."""

import json
import os
from pathlib import Path
import secrets
import sys
import time
import unittest
from unittest.mock import patch
import uuid

import test_checkouts
from checkouts import control, git


START = "refs/heads/whitewh/sample-slot-2"


def identity():
    return str(uuid.uuid4())


def ref(folder, *args):
    return git(folder, *args).decode().strip()


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and Path("/usr/bin/git").is_file(), "Linux Git and opted-in Bubblewrap worker required")
class BranchFlow(unittest.TestCase):
    def setUp(self):
        batch = self.batch = test_checkouts.Checkouts()
        self.addCleanup(batch.doCleanups)
        batch.setUp()
        batch.mixed()
        del batch.data["slots"][1]["task"]
        batch.data["slots"][1].update(account="writer", effort="high")
        batch.data["slots"][2] = dict(agent="codex", placement="shared")
        batch.spec.write_bytes(control.encode(batch.data))
        self.worker = batch.root / "sample-slot-2"
        self.blocker = self.worker / "keep.txt"
        self.dirty = self.busy = self.changed_effort = False
        self.busy_checks = 0
        self.origins, self.tickets, self.sent, self.commits = {}, {}, {}, {}
        self.starts, self.messages = [], []

        # A dirty shared checkout is legitimate. Keep its actual index, contents and branch intact.
        original = batch.repo / "sum.c"
        original.write_text("staged work")
        git(batch.repo, "add", "sum.c")
        original.write_text("working copy")
        notes = batch.repo / "private.txt"
        notes.write_text("local notes")
        index = Path(ref(batch.repo, "rev-parse", "--path-format=absolute", "--git-path", "index"))
        self.files = {p: (p.read_bytes(), p.stat().st_ctime_ns) for p in (original, notes, index)}
        for override in (patch.object(control.session_host.Host, "_run", self.owner),
                         patch.object(control, "wait_cycle", return_value=None),
                         patch.object(time, "sleep", return_value=None)):
            override.start()
            self.addCleanup(override.stop)

        approval = batch.create()
        self.assertEqual(batch.call("install", approval)["status"], "active")
        args = ["--batch", str(batch.root / ".whitewh-sample.batch"), "--slot", "2"]
        self.pin = self.branches("plan", *args)["scopeSha256"]
        enabled = self.branches("enable", *args, "--scope", self.pin)
        self.assertEqual(enabled["status"], "enabled")
        self.assertEqual(self.control("audit")["rows"], [])
        self.assertEqual(ref(self.worker, "symbolic-ref", "HEAD"), START)
        self.click("add", "Record the first change")
        self.click("add", "[1] Record the second change")
        self.click("open", "2")
        self.click("assign", "2")
        self.click("home")
        self.click("approve")

    def control(self, action, *options):
        return control.execute(control.parse([action, "--operator", str(self.batch.operator), *options]))

    def branches(self, action, *options):
        import branches
        return branches.execute(branches.parse([action, "--operator", str(self.batch.operator), *options]))

    def click(self, action, value=None):
        offer = self.control("view")["offer"]
        args = ["--value", value] if value else []
        self.assertEqual(self.control("command", "--id", action, "--offer", offer, *args), {"status": "applied"})

    def owner(self, argv, stdin):
        self.assertEqual(argv[0], "/usr/bin/false")
        if argv[-1] in ("version", "--describe"):
            return self.batch.owner(argv, stdin)
        if argv[1] == "--expect-machine":
            self.assertEqual(argv[2:4], [self.batch.data["machine"], "inspect"])
            origin, slot = self.origins[argv[4]]
            busy = self.busy and Path(slot["folder"]) == self.worker and (4, "Review #1 A1") in self.messages
            if busy:
                self.busy_checks += 1
            changed = self.changed_effort and Path(slot["folder"]) == self.worker and (4, "Review #1 A1") in self.messages
            return control.encode(dict(origin, activity="busy" if busy else "idle", agent=slot["agent"], cwd=slot["folder"],
                                       account_id=slot.get("account"), model=slot.get("model"),
                                       effort="low" if changed else slot.get("effort")))
        self.assertEqual(argv[1:3], ["extension", "provider"])
        verb = argv[3]
        if verb == "origin":
            return control.encode(self.origins[argv[4]][0])
        body = json.loads(stdin)
        if verb == "authorize":
            self.targets = {s["target"]: (i, s) for i, s in enumerate(body["slots"], 1)}
            return self.batch.owner(argv, stdin)
        request = body["request"]
        if verb == "start":
            number, slot = self.targets[body["target"]]
            name = f"codex/fixture/member{number}"
            self.assertNotIn(name, self.origins)
            self.starts.append((number, ref(Path(slot["folder"]), "symbolic-ref", "HEAD")))
            origin = dict(name=name, machine_id=self.batch.data["machine"], launch_id=request,
                          session_id=identity(), run_id=identity(), conversation_id=identity(),
                          fingerprint=secrets.token_hex(32))
            self.origins[name] = (origin, slot)
            result = dict(status="started", owner=origin["machine_id"], request=request, name=name,
                          session_id=origin["session_id"], run_id=origin["run_id"])
        elif verb == "expect":
            self.assertNotIn(request, self.tickets)
            self.tickets[request] = identity()
            result = dict(ticket=self.tickets[request])
        elif verb == "send":
            self.assertNotIn(request, self.sent)
            number, slot = self.targets[body["target"]]
            origin = body["origin"]
            self.assertEqual(self.origins[origin["name"]], (origin, slot))
            wire = json.loads(body["wire"])
            self.assertIn(self.tickets[request], wire["text"])
            self.assertEqual(wire["request_id"], request)
            stage = wire["text"].split(". ", 1)[0]
            self.sent[request] = stage
            self.messages.append((number, stage))
            self.deliver(Path(slot["folder"]), stage)
            result = dict(status="submitted", request_id=request, digest=control.digest(body["wire"].encode()),
                          transport="terminal", **{k: origin[k] for k in ("name", "run_id", "conversation_id")})
        elif verb == "receipt":
            if request not in self.sent and self.changed_effort:
                self.assertNotIn(request, self.tickets)
                return control.encode(dict(status="absent", active=True))
            self.assertIn(request, self.sent)
            result = dict(status="confirmed", active=True, value=1)
        else:
            self.fail(verb)
        return control.encode(result)

    def deliver(self, folder, stage):
        if stage.startswith("Review "):
            self.assertEqual(folder, self.batch.repo)
            if self.dirty and stage == "Review #1 A1":
                self.blocker.write_text("preserve this work")
            return
        self.assertEqual(folder, self.worker)
        number = len(self.commits) + 1
        self.assertEqual(stage, f"Work #{number} A1")
        self.assertEqual(ref(folder, "symbolic-ref", "HEAD"), f"{START}-task-{number}")
        self.assertEqual(ref(folder, "rev-parse", "HEAD"), self.batch.head)
        path = folder / "sum.c"
        self.assertEqual(path.read_bytes(), git(folder, "show", self.batch.head + ":sum.c"))
        path.write_text(f"/* task {number} */\n")
        git(folder, "commit", "-am", f"Record change {number}")
        self.commits[number] = ref(folder, "rev-parse", "HEAD")

    def assert_complete(self, result):
        self.assertEqual((result["status"], result["completed"]), ("done", 2))
        self.assertEqual(self.starts, [(2, START), (4, self.batch.base)])
        self.assertEqual(self.messages, [(2, "Work #1 A1"), (4, "Review #1 A1"),
                                         (2, "Work #2 A1"), (4, "Review #2 A1")])
        rows = self.control("audit")["rows"]
        self.assertEqual(len(rows), 6)
        self.assertTrue(all(r["state"] == "confirmed" for r in rows))
        self.assertEqual({r["request"]: r["result"] for r in rows if r["op"] == "send"},
                         {request: 1 for request in self.sent})
        history = self.branches("status")
        self.assertEqual(history["scopeSha256"], self.pin)
        self.assertEqual([(s["task"], s["branch"]) for s in history["switches"]],
                         [(n, f"{START}-task-{n}") for n in (1, 2)])
        self.assertTrue(all(s["confirmed"] is not None for s in history["switches"]))
        self.assertEqual(ref(self.worker, "rev-parse", START), self.batch.head)
        for number in (1, 2):
            branch = f"{START}-task-{number}"
            self.assertEqual(ref(self.worker, "rev-parse", branch), self.commits[number])
            self.assertEqual(ref(self.worker, "rev-parse", branch + "^"), self.batch.head)
        self.assertEqual(ref(self.batch.repo, "symbolic-ref", "HEAD"), self.batch.base)
        self.assertEqual(ref(self.batch.repo, "rev-parse", "HEAD"), self.batch.head)
        for path, before in self.files.items():
            self.assertEqual((path.read_bytes(), path.stat().st_ctime_ns), before)

    def test_same_member_starts_once_and_gets_two_independent_branches(self):
        self.assert_complete(self.control("run", "--steps", "32"))

    def test_effort_change_before_checkout_retires_send_even_after_restoration(self):
        self.changed_effort = True
        self.control("run", "--steps", "24")
        row = self.control("audit")["rows"][-1]
        self.assertEqual((row["id"], row["state"]), ("work-2-1", "refused"))
        self.assertNotIn(row["request"], self.tickets)
        self.changed_effort = False
        self.control("run", "--steps", "4")
        self.assertEqual(self.control("audit")["rows"][-1], row)
        self.assertEqual(len(self.sent), 2)
        self.assertEqual(len(self.branches("status")["switches"]), 1)
        self.assertEqual(ref(self.worker, "symbolic-ref", "HEAD"), START + "-task-1")

    def assert_waiting(self):
        row = self.control("audit")["rows"][-1]
        self.assertEqual((row["id"], row["state"]), ("work-2-1", "reserved"))
        self.assertNotIn(row["request"], self.tickets)
        self.assertEqual(len(self.sent), 2)
        self.assertEqual(len(self.branches("status")["switches"]), 1)
        self.assertEqual(ref(self.worker, "symbolic-ref", "HEAD"), START + "-task-1")
        self.assertEqual(git(self.worker, "for-each-ref", "--", START + "-task-2"), b"")
        return row["request"]

    def assert_resumes(self, request):
        self.assert_complete(self.control("watch", "--seconds", "40", "--until-done"))
        self.assertEqual(self.sent[request], "Work #2 A1")

    def test_dirty_transition_preserves_original_unsent_reservation_until_clean(self):
        self.dirty = True
        with self.assertRaisesRegex(control.Refused, "^branch_checkout_not_ready$"):
            self.control("run", "--steps", "32")
        request = self.assert_waiting()
        self.assertEqual(self.blocker.read_text(), "preserve this work")
        self.blocker.unlink()
        self.assert_resumes(request)

    def test_busy_member_stays_on_first_branch_until_idle(self):
        self.busy = True
        report = self.control("run", "--steps", "16")
        self.assertEqual((report["status"], report["completed"]), ("active", 1))
        self.assertGreater(self.busy_checks, 0)
        request = self.assert_waiting()
        self.busy = False
        self.assert_resumes(request)
