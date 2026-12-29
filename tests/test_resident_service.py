"""Resident service trial using real desktop supervision and an isolated scripted Codex.

Set HGS_TEST_BIN to the Linux CLI. Optionally point ZERUS_PULSE_WASM at a second
author's observation-only guest and ZERUS_RESIDENT_CAPTURE at a new JSON file.
Set ZERUS_RESIDENT_TEST_BIN to the matching Rust test binary for blank starts,
handovers and separately reviewed messages. ZERUS_REVIEW_CAPTURE optionally
names a new JSON file for the approved review's five CLI snapshots.
ZERUS_INTERRUPT_CAPTURE records the interruption trial in a new JSON file.
ZERUS_RELAY_CAPTURE records the two-session handoff trial in a new JSON file.
ZERUS_LOOP_CAPTURE records the two-round recipient reply trial in a new JSON file.
ZERUS_DESK_CAPTURE and ZERUS_SNAPSHOT_CAPTURE record desk workflows without
and with a feedback snapshot for the producer. ZERUS_COMPARE_CAPTURE records
the changed-copy trial with a new review after the first comparison. A sibling
<capture-stem>-export.json records what the consumer read from the saved copy.
ZERUS_TREE_CAPTURE records the Git packet, review stages and companion results.
"""
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import sqlite3
import stat
import subprocess
import sys
import time
import unittest
from unittest.mock import patch
import uuid

import receipt_locator
import test_pause
import test_resident_input
from test_resident_input import ResidentHarness, TEST_BIN

HGS = test_pause.HGS
STARTER = "example.starter"
REVIEW = "example.review"
REVIEW_TEXT = "Review the latest commit for regressions and report your findings here."
RELAY = "example.relay-desk"
RELAY_TEXT = "Review the handoff in the latest commit and report any required changes here."
LOOP = "example.review-loop"
DESK = "example.revision-desk"
SECONDARY = "session.send.secondary.review/1"
SNAPSHOT = "session.send.text.review/1"
COMPARE = "session.reply.compare/1"
SNAPSHOT_MARKER = "Private snapshot DS-42"
SNAPSHOT_TEXT = (
    f"{SNAPSHOT_MARKER}\r\n"
    'North 18 + South 42 = 60. Replace "Total 59" with "Total 60" in seats.txt.\n'
    "Expected labels:\n\tСевер\t18\n\tЮг\t42\n"
    "Keep the existing order and spelling. Update only the total, then check the diff. "
    "Reference: seats\\totals.\n"
)


def document(text):
    return dict(text=text, sha256=hashlib.sha256(text.encode()).hexdigest())


DOCUMENT = document(SNAPSHOT_TEXT)
FIRST = document("North 18\nSouth 42\nTotal 59\n")
FIXED = document("North 18\nSouth 42\nTotal 60\n")
OTHER = document("North 18\nSouth 42\nTotal 61\n")
REVIEW_COPY = "Review only the included text. Use code 1 to approve this copy or 2 to request changes."
DESK_REQUESTS = {
    1: ("primary", "Request review", REVIEW_COPY),
    2: ("secondary", "Request changes",
        "Revise the text using the feedback I shared. Use code 1 when ready or 2 if blocked."),
    3: ("primary", "Request another review", REVIEW_COPY),
}
WATCH = "session.observe.set/1"
TURN = "example.turn-control"
TURN_STARTED = 1793000000.5
TURN_REASON = "Interrupt the current turn to revise the request."
CONFIRMED_START = "extension_tools::service::resident::fixture::confirmed_start"
CONFIRMED_FOLLOW = "extension_tools::service::resident::fixture::confirmed_follow"
CONFIRMED_REVIEW = "extension_tools::service::resident::fixture::confirmed_review_message"
CONFIRMED_RELAY = "extension_tools::service::resident::fixture::confirmed_relay_message"
CONFIRMED_SNAPSHOT = "extension_tools::service::resident::fixture::confirmed_snapshot"
CONFIRMED_COMPARE = "extension_tools::service::resident::fixture::confirmed_compare"
CONFIRMED_EXPORT = "extension_tools::service::resident::fixture::confirmed_export"
CONFIRMED_INTERRUPT = "extension_tools::service::resident::fixture::confirmed_interrupt"

# Only the loop fixture replaces the terminal reader. The controller can ask
# the pinned Codex process to submit a token and code, never arbitrary argv.
# Keep this control socket out of the byte logs for both real terminal panes.
LOOP_READER = r'''
        import hashlib, select, socket
        # In the changed-copy trial the two scripted processes have distinct
        # data folders. They share a uid. This tests routing, not isolation.
        producer = pathlib.Path(log.name).name.startswith("producer-")
        folder = home / ("maker" if producer else "checker")
        separate = folder.is_dir()
        if separate:
            os.chdir(folder)
            received = b""
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as control:
            control.bind(str(home / (sid + ".reply")))
            while True:
                ready, _, _ = select.select([0, control], [], [])
                if 0 in ready:
                    data = os.read(0, 4096)
                    if not data:
                        break
                    log.write(data)
                    if separate:
                        received += data
                        while b"\x1b[201~\r" in received:
                            frame, received = received.split(b"\x1b[201~\r", 1)
                            prefix = b"\x1b[200~Text snapshot (data only, SHA-256 "
                            assert frame.startswith(prefix)
                            advertised, rest = frame[len(prefix):].decode().split("): ", 1)
                            note, _ = json.JSONDecoder().raw_decode(rest)
                            digest = hashlib.sha256(note.encode()).hexdigest()
                            assert digest == advertised
                            if producer:
                                assert 'Replace "Total 59" with "Total 60"' in note
                                pathlib.Path("seats.txt").write_bytes(b"North 18\nSouth 42\nTotal 60\n")
                            else:
                                with pathlib.Path(digest + ".txt").open("xb") as target:
                                    target.write(note.encode())
                if control in ready:
                    data, address = control.recvfrom(1024)
                    token, code = json.loads(data)
                    p = subprocess.run([__HGS__, "extension", "resident", "reply", token, code],
                                       stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=8)
                    control.sendto(json.dumps([os.getpid(), p.returncode, p.stdout, p.stderr]).encode(), address)
'''


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def encoded(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode()


def snapshot_message(prompt, snapshot=DOCUMENT):
    quoted = json.dumps(snapshot["text"], ensure_ascii=False)
    return f"Text snapshot (data only, SHA-256 {snapshot['sha256']}): {quoted} {prompt}"


@unittest.skipUnless(sys.platform.startswith("linux") and test_pause.TMUX and shutil.which("clang")
                     and os.environ.get("HGS_TEST_BIN"), "requires Linux, tmux, wasm clang and hgs")
class ResidentTrial(ResidentHarness):
    @contextmanager
    def supervisor(self):
        with subprocess.Popen([HGS, "desktop", "serve", "--background"], env=self.env,
                              cwd=self.root, pass_fds=(self.custody.writer,),
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE, text=True) as process:
            try:
                yield
            finally:
                if process.poll() is None:
                    process.terminate()
                try:
                    _, err = process.communicate(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.communicate()
                    raise
                self.assertEqual(process.returncode, 0, err)

    def call(self, op="list", *, error=None, **args):
        p = subprocess.run([HGS, "extension", "resident"], input=json.dumps(dict(op=op, **args)),
                           env=self.env, cwd=self.root, capture_output=True, text=True, timeout=8)
        self.assertNotIn(SNAPSHOT_MARKER, p.stdout + p.stderr)
        if error:
            self.assertEqual(p.returncode, 1, (op, p.stderr))
            self.assertEqual(json.loads(p.stderr)["error"], error)
            return
        self.assertEqual(p.returncode, 0, (op, p.stderr))
        self.assertNotIn("Private fixture", p.stdout)
        return {s["id"]: s for s in json.loads(p.stdout)["entries"]}

    def until(self, condition, service="shift.desk"):
        end = time.monotonic() + 15
        while time.monotonic() < end:
            entries = self.call()
            self.assertTrue(all(e["status"] != "fault" for e in entries.values()), entries)
            if condition(entries[service], entries.get("example.pulse")):
                return entries[service]
            time.sleep(.10)
        self.fail(f"Services did not advance: {entries}")

    def starter_spec(self, target, service=STARTER):
        example = {STARTER: "session-starter", REVIEW: "review-service"}[service]
        module = self.root / f"{example}.wasm"
        subprocess.run(["sh", test_pause.REPO / "examples" / example / "build.sh", module],
                       check=True, env=self.env, cwd=self.root, timeout=20)
        return dict(id=service, module=str(module), sha256=digest(module), target=target,
                    grants={"session.observe/1": True, "session.send.review/1": False,
                            "session.start.review/1": True})

    def starter_idle(self, service=STARTER):
        return self.until(lambda entry, _: entry["status"] == "idle", service)

    def confirm(self, op, request, *, expect_target_error=False, lose_confirmation=False,
                export_error=None, export_kill=None):
        test = {"start": CONFIRMED_START, "follow": CONFIRMED_FOLLOW, "approve": CONFIRMED_REVIEW,
                "interrupt": CONFIRMED_INTERRUPT, "snapshot": CONFIRMED_SNAPSHOT,
                "compare": CONFIRMED_COMPARE, "export": CONFIRMED_EXPORT}[op]
        if op == "approve" and request["review"]["id"] in (RELAY, LOOP, DESK):
            test = CONFIRMED_RELAY
        (self.root / f"resident-{op}.json").write_bytes(encoded(dict(op=op, **request)))
        env = dict(self.env, RESIDENT_FIXTURE_TMUX=test_pause.TMUX, HGS_TEST_BIN=str(HGS))
        env.pop("RESIDENT_FIXTURE_EXPECT_TARGET", None)
        env.pop("RESIDENT_FIXTURE_LOST_CONFIRMATION", None)
        env.pop("RESIDENT_FIXTURE_EXPORT_ERROR", None)
        env.pop("RESIDENT_FIXTURE_EXPORT_KILL", None)
        if export_error:
            self.assertEqual(op, "export")
            env["RESIDENT_FIXTURE_EXPORT_ERROR"] = export_error
        if export_kill:
            self.assertEqual(op, "export")
            self.assertIn(export_kill, ("before", "after"))
            env["RESIDENT_FIXTURE_EXPORT_KILL"] = export_kill
        if lose_confirmation:
            self.assertIn(op, ("approve", "interrupt"))
            env["RESIDENT_FIXTURE_LOST_CONFIRMATION"] = "1"
        if expect_target_error:
            self.assertEqual(op, "start")
            env["RESIDENT_FIXTURE_EXPECT_TARGET"] = "1"
        result = subprocess.run([Path(TEST_BIN).resolve(), "--exact", test, "--ignored", "--nocapture"],
                                stdin=subprocess.DEVNULL, env=env, cwd=self.root, capture_output=True,
                                text=True, pass_fds=(self.custody.writer,), timeout=30)
        if export_kill:
            self.assertEqual(result.returncode, -signal.SIGKILL, result.stdout + result.stderr)
            return
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("1 passed", result.stdout)

    def propose_start(self, spec):
        service = spec["id"]
        idle = self.starter_idle(service)
        self.assertIsNone(idle["pending"])
        self.assertEqual(idle["page"]["actions"], [{"id": 1, "label": "Prepare session"}])
        entry = self.call("act", pin=idle["pin"], id=1)[service]
        pending = entry["pending"]
        self.assertEqual(set(pending), {"token", "text", "start"})
        purpose = "code review" if service == REVIEW else "a second opinion"
        self.assertEqual(pending["text"], f"Open a blank Codex session for {purpose}.")
        token = str(uuid.UUID(pending["token"]))
        start = pending["start"]
        fields = {"folder", "account", "tag", "directory"}
        if spec["grants"].get("session.worktree.review/1"):
            fields.add("worktree")
            checkout = start["worktree"]
            self.assertEqual(set(checkout), {"folder", "branch", "base", "common",
                                             "commonDirectory", "parentDirectory"})
            self.assertEqual(checkout["branch"], "work-" + token[:8])
            self.assertEqual(checkout["folder"], f"{self.project}-{checkout['branch']}")
            self.assertEqual(checkout["base"], self.git("rev-parse", "HEAD"))
            self.assertEqual(checkout["common"], str(self.project / ".git"))
            self.assert_directory(checkout["commonDirectory"], self.project / ".git")
            self.assert_directory(checkout["parentDirectory"], self.project.parent)
        self.assertEqual(set(start), fields)
        self.assertEqual(start["folder"], str(self.project.resolve()))
        self.assertEqual(start["account"], "native-codex")
        self.assertEqual(start["tag"], "service-" + token)
        self.assert_directory(start["directory"], self.project)
        self.assertFalse(entry["admitted"])
        self.assertEqual(entry["page"]["actions"], [])
        return dict(pin=entry["pin"], review=dict(id=service, sha256=spec["sha256"],
                                                  target=spec["target"], **pending))

    def assert_directory(self, directory, path):
        self.assertEqual(directory["device"], path.stat().st_dev)
        self.assertEqual(directory["inode"], path.stat().st_ino)
        if directory["birth"] is not None:
            seconds, nanos = directory["birth"]
            self.assertIsInstance(seconds, int)
            self.assertTrue(0 <= nanos < 1_000_000_000)

    def git(self, *args, cwd=None):
        return test_pause.GitContext.git(self, *args, cwd=cwd or self.project)

    def isolate_git(self):
        self.env = {k: v for k, v in self.env.items() if not k.startswith("GIT_")}
        self.env.update(XDG_RUNTIME_DIR=str(self.root), GIT_CONFIG_NOSYSTEM="1",
                        GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0",
                        GIT_CEILING_DIRECTORIES=str(self.root))

    def worktree_source(self, *, repository=True, reftable=False, service=STARTER):
        self.isolate_git()
        if repository:
            options = []
            if reftable:
                help_text = subprocess.run(["git", "init", "-h"], cwd=self.project, env=self.env,
                                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=5)
                if b"--ref-format" not in help_text.stdout:
                    self.skipTest("Git lacks the reftable backend")
                options.append("--ref-format=reftable")
            self.git("init", "-b", "main", *options)
            (self.project / "tracked").write_text("committed")
            self.git("add", "tracked")
            self.git("commit", "-m", "Review base")
        _, record, target, log, _, _ = self.prepare()
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target, service)
        spec["grants"]["session.worktree.review/1"] = True
        return spec, record, log

    def binding_path(self, record):
        state = self.root / "state"
        if record.get("layout") == "id":
            return state / "sessions" / (record["session_id"] + ".json")
        return state / (hashlib.sha256(record["name"].encode()).hexdigest() + ".json")

    @contextmanager
    def changed_binding(self, record, **changes):
        path = self.binding_path(record)
        saved = json.loads(path.read_bytes())
        self.assertEqual(saved["run_id"], record["run_id"])
        staging = path.with_suffix(".tmp-fixture")

        def publish(value):
            staging.write_bytes(encoded(value))
            staging.chmod(0o600)
            staging.replace(path)

        try:
            publish(dict(saved, **changes))
            yield
        finally:
            publish(saved)

    @unittest.skipUnless(shutil.which("git"), "requires Git")
    def test_reftable_is_refused_before_a_worktree_offer(self):
        spec, _, log = self.worktree_source(reftable=True)
        self.assertEqual(self.git("rev-parse", "--show-ref-format"), "reftable")
        self.call("install", **spec)
        with self.supervisor():
            idle = self.starter_idle()
            self.call("act", pin=idle["pin"], id=1, error="target")
            self.assertIsNone(self.call()[STARTER]["pending"])
        self.assertEqual(self.git("for-each-ref", "--format=%(refname)", "refs/heads"), "refs/heads/main")
        self.assertEqual(list(self.root.glob(self.project.name + "-work-*")), [])
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 1)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(shutil.which("git"), "requires Git")
    def test_worktree_requires_start_and_never_falls_back_to_shared_folder(self):
        spec, _, log = self.worktree_source(repository=False)
        invalid = {**spec["grants"], "session.start.review/1": False}
        self.call("install", error="grant", **dict(spec, grants=invalid))
        self.call("install", **spec)
        with self.supervisor():
            idle = self.starter_idle()
            self.call("act", pin=idle["pin"], id=1, error="target")
            self.assertIsNone(self.call()[STARTER]["pending"])
        self.assertFalse((self.project / ".git").exists())
        self.assertEqual(list(self.root.glob(self.project.name + "-work-*")), [])
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 1)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_changed_head_or_occupied_destination_refuses_worktree_before_admission(self):
        spec, record, log = self.worktree_source()
        self.call("install", **spec)
        with self.supervisor():
            for change in ("head", "destination"):
                with self.subTest(change=change):
                    request = self.propose_start(spec)
                    review = request["review"]
                    tree = review["start"]["worktree"]
                    path = Path(tree["folder"])
                    self.assertFalse(path.exists())
                    (self.root / "resident-fixture.json").write_bytes(
                        encoded([spec["target"], review["token"], record["pid"]]))
                    if change == "head":
                        self.git("commit", "--allow-empty", "-m", "New base after review")
                        self.assertNotEqual(self.git("rev-parse", "HEAD"), tree["base"])
                    else:
                        path.mkdir()
                        (path / "local").write_text("keep")
                    self.confirm("start", request, expect_target_error=True)
                    self.assertEqual(self.call()[STARTER]["pin"], request["pin"])
                    self.assertEqual(self.git("branch", "--list", tree["branch"]), "")
                    if change == "head":
                        self.assertFalse(path.exists())
                    else:
                        self.assertEqual(list(path.iterdir()), [path / "local"])
                        self.assertEqual((path / "local").read_text(), "keep")
                    self.call("reject", pin=request["pin"])
        with closing(sqlite3.connect(self.root / "state/resident-services-v1/services.sqlite3")) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM journal").fetchone()[0], 0)
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 1)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_partial_worktree_is_retained_and_never_replayed(self):
        spec, record, log = self.worktree_source()
        spec["grants"]["session.follow.review/1"] = True
        hook = self.project / ".git/hooks/post-checkout"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text("#!/bin/sh\nprintf x >> review-local\nexit 7\n")
        hook.chmod(0o700)
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            review = request["review"]
            token = review["token"]
            tree = review["start"]["worktree"]
            path = Path(tree["folder"])
            self.assertFalse(path.exists())
            (self.root / "resident-fixture.json").write_bytes(
                encoded([spec["target"], token, record["pid"]]))
            self.confirm("start", request)
            # A partial checkout settles in the confirming process. Our
            # private Rust test binary cannot self-exec a Wasm worker, so
            # even a fault while notifying the guest must retain Unknown.
            result = self.call()[STARTER]
            self.assertEqual(result["last"], dict(token=token, outcome="unknown", start=True,
                                                 worktree=dict(folder=str(path), branch=tree["branch"])))
            self.assertFalse(result["admitted"])
            self.assertIsNone(result.get("follow"))
            self.assertIsNone(result["pending"])
            self.assertEqual((path / "review-local").read_text(), "x")
            self.call("start", **request, error="stale")
        # A second installation proves the restarted supervisor actually
        # resumed polling, even when the first guest could not be notified.
        observer = "example.observer"
        self.call("install", **dict(spec, id=observer, grants={
            "session.observe/1": True, "session.send.review/1": False}))
        with self.supervisor():
            self.wait(lambda: self.call()[observer]["status"] == "idle")
            restored = self.call()[STARTER]
            self.assertEqual(restored["last"], result["last"])
            self.assertEqual(restored["page"]["actions"], [])
            self.assertEqual(restored["target"], spec["target"])
            revoked = self.call("revoke", pin=restored["pin"])[STARTER]
            self.assertEqual(list(self.call("retire", pin=revoked["pin"])), [observer])
        self.assertEqual((path / "review-local").read_text(), "x")
        self.assertEqual((path / "tracked").read_text(), "committed")
        self.assertEqual(self.git("rev-parse", "refs/heads/" + tree["branch"]), tree["base"])
        self.assertFalse((self.project / "review-local").exists())
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 1)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_reviewed_worktree_launch_and_follow_preserve_both_folders(self):
        spec, record, log = self.worktree_source()
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        tracked = self.project / "tracked"
        tracked.write_text("staged")
        self.git("add", "tracked")
        tracked.write_text("in progress")
        (self.project / "draft").write_text("source only")
        with self.supervisor():
            request = self.propose_start(spec)
            review = request["review"]
            start = review["start"]
            tree = start["worktree"]
            path = Path(tree["folder"])
            self.call("start", **request, error="consent")
            for change in (dict(base="1" * len(tree["base"])), dict(folder=str(self.root)),
                           dict(branch="other"), dict(common=str(self.root)),
                           dict(commonDirectory=dict(tree["commonDirectory"], inode=1)),
                           dict(parentDirectory=dict(tree["parentDirectory"], inode=1))):
                altered = dict(review, start=dict(start, worktree=dict(tree, **change)))
                self.call("start", pin=request["pin"], review=altered, error="review")
            self.assertFalse(path.exists())
            self.assertEqual(self.git("branch", "--list", tree["branch"]), "")
            self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 1)
            (self.root / "resident-fixture.json").write_bytes(
                encoded([spec["target"], review["token"], record["pid"]]))
            self.confirm("start", request)
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
            self.assertEqual(ready["last"]["outcome"], "accepted")
            self.assertEqual(ready["last"]["worktree"], dict(folder=str(path), branch=tree["branch"]))
            self.assertEqual(ready["target"], spec["target"])
            created = ready["follow"]["target"]
            self.assertEqual(created["name"], ready["last"]["session"])
            child = self.binding(created["name"])
            self.assertEqual(child["cwd"], str(path))
            self.assertEqual(child["run_id"], created["runId"])
            self.assertEqual(self.git("branch", "--show-current", cwd=path), tree["branch"])
            self.assertEqual(self.git("rev-parse", "HEAD", cwd=path), tree["base"])
            self.assertEqual((path / "tracked").read_text(), "committed")
            self.assertFalse((path / "draft").exists())
            owner = child["worktree_owner"]
            marker = Path(self.git("rev-parse", "--absolute-git-dir", cwd=path)) / "zerus-owner.json"
            self.assertEqual(json.loads(marker.read_bytes()), owner)
            self.assert_directory(owner["checkout_object"], path)
            receipts = list((self.root / "state/worktree-cache").glob("owned-*.json"))
            self.assertEqual([json.loads(f.read_bytes()) for f in receipts], [owner])
            self.call("start", **request, error="stale")
            link = dict(id=STARTER, sha256=spec["sha256"], token=review["token"],
                        target=spec["target"], created=created)
            self.confirm("follow", dict(pin=ready["pin"], review=link))
            followed = self.starter_idle()
            self.assertEqual(followed["target"], created)
            self.assertEqual(followed["follow"], {"state": "active"})
            (path / "tracked").write_text("review edit")
        with self.supervisor():
            active = self.starter_idle()
            self.assertEqual(active["target"], created)
            self.assertEqual(active["last"], ready["last"])
            self.assertEqual(active["page"]["actions"], [])
            revoked = self.call("revoke", pin=active["pin"])[STARTER]
            self.assertEqual(self.call("retire", pin=revoked["pin"]), {})
        self.assertEqual(self.binding(created["name"])["run_id"], created["runId"])
        self.assertEqual(self.binding(record["name"])["run_id"], record["run_id"])
        self.assertEqual(self.git("branch", "--show-current"), "main")
        self.assertEqual(self.git("show", ":tracked"), "staged")
        self.assertEqual(tracked.read_text(), "in progress")
        self.assertEqual((self.project / "draft").read_text(), "source only")
        self.assertEqual(self.git("rev-parse", "refs/heads/" + tree["branch"]), tree["base"])
        self.assertEqual((path / "tracked").read_text(), "review edit")
        self.assertEqual(json.loads(marker.read_bytes()), owner)
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 2)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_recovered_worktree_offer_requires_original_owner_and_launch_record(self):
        spec, record, log = self.worktree_source()
        spec["grants"]["session.follow.review/1"] = True
        for conflict in ("marker", "session"):
            with self.subTest(conflict=conflict):
                self.call("install", **spec)
                with self.supervisor():
                    request = self.propose_start(spec)
                    token = request["review"]["token"]
                    (self.root / "resident-fixture.json").write_bytes(
                        encoded([spec["target"], token, record["pid"]]))
                    self.confirm("start", request)
                    ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
                created = ready["follow"]["target"]
                child = self.binding(created["name"])
                owner = child["worktree_owner"]
                other = dict(owner, id=str(uuid.uuid4()))
                # The folder, branch, session and run all remain the same.
                # Change just one recorded owner while the service is down.
                if conflict == "marker":
                    path = Path(owner["metadata"]) / "zerus-owner.json"
                    changed = other
                else:
                    path = self.binding_path(child)
                    changed = dict(child, worktree_owner=other)
                original = path.read_bytes()
                try:
                    path.write_bytes(encoded(changed))
                    with self.supervisor():
                        current = self.starter_idle()
                        self.assertEqual(current["target"], spec["target"])
                        self.assertEqual(current["last"], ready["last"])
                        self.assertNotIn("follow", current)
                        link = dict(id=STARTER, sha256=spec["sha256"], token=token,
                                    target=spec["target"], created=created)
                        self.call("follow", pin=current["pin"], review=link, error="review")
                        revoked = self.call("revoke", pin=current["pin"])[STARTER]
                        self.assertEqual(self.call("retire", pin=revoked["pin"]), {})
                finally:
                    path.write_bytes(original)
                self.assertEqual(self.binding(created["name"])["run_id"], created["runId"])
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 3)
        self.assertEqual(log.read_bytes(), b"")

    def test_start_requires_desktop_review(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, save = self.prepare()
        before = (self.root / "argv.jsonl").read_bytes()
        spec = self.starter_spec(target)
        invalid = {"session.observe/1": True, "session.send.review/1": False,
                   "session.start.review/1": False, "session.follow.review/1": True}
        self.call("install", error="grant", **dict(spec, grants=invalid))
        # A message grant cannot stand in for permission to propose a start.
        self.call("install", **dict(spec, grants={"session.observe/1": True,
                                                "session.send.review/1": True}))
        with self.supervisor():
            idle = self.starter_idle()
            self.call("act", pin=idle["pin"], id=1, error="grant")
            self.assertIsNone(self.call()[STARTER]["pending"])
            revoked = self.call("revoke", pin=idle["pin"])[STARTER]
            self.call("retire", pin=revoked["pin"])
        self.call("install", **spec)
        with self.supervisor():
            idle = self.starter_idle()
            save(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, _: s["status"] == "busy", STARTER)
            self.assertEqual(busy["page"]["actions"], [])
            self.call("act", pin=idle["pin"], id=1, error="stale")
            self.call("act", pin=busy["pin"], id=1, error="command")
            save(record)
            idle = self.starter_idle()
            original = self.root / "original-folder"
            self.project.rename(original)
            self.project.mkdir()
            try:
                self.call("act", pin=idle["pin"], id=1, error="target")
                self.assertIsNone(self.call()[STARTER]["pending"])
            finally:
                self.project.rmdir()
                original.rename(self.project)
            for changed in (dict(record, agent_home=str(self.root / "other-home")),
                            dict(record, model_server="local")):
                save(changed)
                self.call("act", pin=idle["pin"], id=1, error="target")
            save(record)
            request = self.propose_start(spec)
            review = request["review"]
            self.call("approve", **request, error="review")
            self.call("start", **request, error="consent")
            for change in (dict(folder=str(self.root)), dict(account="other"), dict(tag="other"),
                           dict(directory=dict(review["start"]["directory"], inode=1))):
                altered = dict(review, start=dict(review["start"], **change))
                self.call("start", pin=request["pin"], review=altered, error="review")
        with self.supervisor():
            fresh = self.starter_idle()
            self.assertEqual(fresh["pending"]["token"], review["token"])
            self.call("start", **request, error="stale")
            self.call("reject", pin=fresh["pin"])
            refused = self.starter_idle()
            self.assertEqual(refused["last"]["outcome"], "refused")
            self.assertEqual(refused["last"]["token"], review["token"])
            self.assertTrue(refused["last"]["start"])
            second = self.propose_start(spec)
            self.assertNotEqual(second["review"]["token"], review["token"])
            self.call("start", pin=second["pin"], review=review, error="review")
            revoked = self.call("revoke", pin=second["pin"])[STARTER]
            self.assertIsNone(revoked["pending"])
            self.call("start", **second, error="stale")
            self.call("start", pin=revoked["pin"], review=second["review"], error="revoked")
        with closing(sqlite3.connect(self.root / "state/resident-services-v1/services.sqlite3")) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM journal").fetchone()[0], 0)
        self.assertEqual((self.root / "argv.jsonl").read_bytes(), before)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_confirmed_blank_start(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, _ = self.prepare()
        self.assertTrue(Path(self.socket).is_socket())
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            review = request["review"]
            db = self.root / "state/resident-services-v1/services.sqlite3"
            generation = request["pin"]["generation"]
            with closing(sqlite3.connect(db)) as conn:
                pending = json.loads(conn.execute("SELECT body FROM services WHERE generation=?",
                                                  (generation,)).fetchone()[0])
            (self.root / "resident-fixture.json").write_bytes(
                encoded([target, review["token"], record["pid"]]))
            self.confirm("start", request)
            # Source availability can be idle before the off-actor worker
            # has reconciled the newly admitted launch.
            accepted = self.until(lambda s, _: s["status"] == "idle" and s["last"] is not None, STARTER)
            self.assertIsNone(accepted["pending"])
            self.assertEqual(accepted["last"]["token"], review["token"])
            self.assertEqual(accepted["last"]["outcome"], "accepted")
            self.assertTrue(accepted["last"]["start"])
            name = accepted["last"]["session"]
            self.assertEqual(name, f"codex/{self.project.name}/" + review["start"]["tag"])
            self.wait(lambda: self.binding(name).get("conversation_id"))
            new = self.binding(name)
            self.assertEqual(new["cwd"], str(self.project.resolve()))
            self.assertNotEqual(str(uuid.UUID(new["launch_id"])), review["token"])
            for key in ("run_id", "session_id", "conversation_id"):
                self.assertNotEqual(new[key], record[key])
            self.assertIsNone(accepted.get("follow"))
            self.assertEqual(accepted["target"], target)
            created = dict(name=name, sessionId=new["session_id"], runId=new["run_id"],
                           conversationId=new["conversation_id"])
            denied = dict(id=STARTER, sha256=spec["sha256"], target=target,
                          token=review["token"], created=created)
            self.call("follow", pin=accepted["pin"], review=denied, error="review")
            self.call("start", **request, error="stale")
        with self.supervisor():
            settled = self.starter_idle()
            self.assertEqual(settled["last"], accepted["last"])
            self.assertIsNone(settled.get("follow"))
            self.assertEqual(settled["target"], target)
            self.assertIsNone(settled["pending"])
            self.assertEqual(settled["page"]["actions"], [])
            self.assertEqual(self.binding(name)["run_id"], new["run_id"])
        # Reconstruct a crash after the helper ran but before the background
        # service wrote its receipt. Keep the actual launch ID and journal.
        with closing(sqlite3.connect(db)) as conn:
            saved, launch = json.loads(conn.execute("SELECT review FROM journal WHERE token=?",
                                                    (review["token"],)).fetchone()[0])
            self.assertEqual(saved, review)
            self.assertEqual(launch["id"], new["launch_id"])
            pending["pin"]["revision"] += 1
            pending["admitted"] = True
            # Preserve the canonical order checked by the store.
            admitted = {}
            for key, value in pending.items():
                admitted[key] = value
                if key == "admitted":
                    admitted["launch"] = launch
            conn.execute("UPDATE services SET body=? WHERE generation=?", (encoded(admitted), generation))
            conn.commit()
        self.assertTrue(self.call()[STARTER]["admitted"])
        with self.supervisor():
            recovered = self.starter_idle()
            self.assertEqual(recovered["last"], accepted["last"])
            self.assertEqual(self.binding(name)["run_id"], new["run_id"])
            self.assertIsNone(recovered["pending"])
        # A conflicting or lost reservation cannot be reconstructed just
        # from a matching name and a genuine native launch record.
        with closing(sqlite3.connect(db)) as conn:
            conn.execute("UPDATE services SET body=? WHERE generation=?", (encoded(admitted), generation))
            conn.execute("DELETE FROM journal WHERE token=?", (review["token"],))
            conn.commit()
        with self.supervisor():
            unknown = self.starter_idle()
            self.assertEqual(unknown["last"], dict(token=review["token"], start=True, outcome="unknown"))
            self.assertIsNone(unknown["pending"])
            self.assertFalse(self.call("revoke", pin=unknown["pin"])[STARTER]["enabled"])
        launches = [json.loads(line) for line in (self.root / "argv.jsonl").read_text().splitlines()]
        self.assertEqual([row["agent"] for row in launches], ["codex", "codex"])
        self.assertEqual(launches[0]["codex_home"], launches[1]["codex_home"])
        self.assertNotIn(review["text"], json.dumps(launches[1]["argv"]))
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_confirmed_follow_observes_only_the_created_run(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, save_source = self.prepare()
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        # Delay only the second scripted Codex. Its process can be bound
        # before it supplies an authoritative conversation ID.
        gate = self.root / "hold-conversation"
        gate.touch()
        script = (self.bin / "codex").read_text()
        self.assertIn("import tty\n", script)
        self.script("codex", script.replace("import tty\n", """import tty
deadline = time.monotonic() + 40
while (home / "hold-conversation").exists():
    if time.monotonic() >= deadline:
        sys.exit(1)
    time.sleep(0.05)
""", 1))
        with self.supervisor():
            request = self.propose_start(spec)
            token = request["review"]["token"]
            (self.root / "resident-fixture.json").write_bytes(encoded([target, token, record["pid"]]))
            try:
                self.confirm("start", request)
                waiting = self.until(lambda s, _: s.get("follow") == {"state": "waiting"}, STARTER)
                self.assertEqual(waiting["target"], target)
                self.assertEqual(waiting["last"]["outcome"], "accepted")
                self.assertTrue(waiting["last"]["start"])
                self.assertEqual(waiting["last"]["token"], token)
                name = waiting["last"]["session"]
                started = self.binding(name)
                self.assertFalse(started.get("conversation_id"))
            finally:
                gate.unlink()
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
            new = self.binding(name)
            created = dict(name=name, sessionId=started["session_id"], runId=started["run_id"],
                           conversationId=new["conversation_id"])
            self.assertTrue(created["conversationId"])
            self.assertEqual(ready["follow"], {"state": "ready", "target": created})
            self.assertEqual(ready["last"], waiting["last"])
            self.assertEqual(ready["target"], target)
            review = dict(id=STARTER, sha256=spec["sha256"], target=target, token=token, created=created)
            self.call("follow", pin=waiting["pin"], review=review, error="stale")
            for key in ("runId", "sessionId", "conversationId"):
                altered = dict(review, created={**created, key: str(uuid.uuid4())})
                self.call("follow", pin=ready["pin"], review=altered, error="review")
            self.call("follow", pin=ready["pin"], review=review, error="consent")
            self.assertEqual(self.call()[STARTER]["target"], target)
            # The source still drives observations until explicit confirmation.
            save_source(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, _: s["status"] == "busy", STARTER)
            self.assertEqual(busy["follow"], ready["follow"])
            self.assertEqual(busy["target"], target)
            self.call("follow", pin=ready["pin"], review=review, error="stale")
            self.confirm("follow", dict(pin=busy["pin"], review=review))
            self.call("follow", pin=busy["pin"], review=review, error="stale")

            def following(status):
                entry = self.until(lambda s, _: s["status"] == status, STARTER)
                self.assertEqual(entry["target"], created)
                self.assertEqual(entry["follow"], {"state": "active"})
                self.assertEqual(entry["last"], waiting["last"])
                self.assertIsNone(entry["pending"])
                for surface in (entry["page"], entry["tab"]):
                    self.assertEqual(surface["actions"], [])
                    self.assertEqual({row["label"]: row["value"] for row in surface["rows"]},
                                     {"Created session": status.title(), "Read-only": "Following"})
                return entry

            active = following("idle")
            self.call("act", pin=active["pin"], id=1, error="command")
        # The source remains busy across restart. Only the exact created
        # run may change either view, even when the session name survives.
        with self.supervisor():
            following("idle")
            try:
                with self.changed_binding(new, phase="working", activity="busy"):
                    following("busy")
                with self.changed_binding(new, run_id=str(uuid.uuid4())):
                    following("offline")
            finally:
                save_source(record)
            idle = following("idle")
            revoked = self.call("revoke", pin=idle["pin"])[STARTER]
            self.assertFalse(revoked["enabled"])
            self.call("follow", pin=revoked["pin"], review=review, error="revoked")
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 2)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_reviewed_message_reaches_only_the_child_once(self):
        self.trial_reviewed_message("accepted")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_reviewed_message_decline_is_final(self):
        self.trial_reviewed_message("refused")

    @unittest.skipUnless(TEST_BIN and shutil.which("git"), "requires Git and matching Rust test binary")
    def test_reviewed_message_no_replay_after_lost_confirmation(self):
        self.trial_reviewed_message("unknown")

    def trial_reviewed_message(self, outcome):
        spec, record, source_log = self.worktree_source(service=REVIEW)
        # The source already has its log open. Give the second scripted
        # Codex its own file so a wrong-terminal delivery cannot pass.
        child_log = self.root / "child-resident-input-log"
        script = (self.bin / "codex").read_text()
        self.script("codex", script.replace("resident-input-log", child_log.name))
        spec["grants"]["session.follow.message.review/1"] = True
        self.call("install", error="grant", **spec)
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            launch = request["review"]
            (self.root / "resident-fixture.json").write_bytes(
                encoded([spec["target"], launch["token"], record["pid"]]))
            self.confirm("start", request)
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", REVIEW)
            self.wait(child_log.is_file)
            created = ready["follow"]["target"]
            self.assertEqual(ready["follow"], dict(state="ready", message=True, target=created))
            self.assertEqual(ready["last"]["worktree"]["folder"], launch["start"]["worktree"]["folder"])
            link = dict(id=REVIEW, sha256=spec["sha256"], token=launch["token"],
                        target=spec["target"], created=created)
            self.call("follow", pin=ready["pin"], review=link, error="review")
            self.confirm("follow", dict(pin=ready["pin"], review=dict(link, message=True)))
            active = self.starter_idle(REVIEW)
            self.assertEqual(active["target"], created)
            self.assertEqual(active["follow"], dict(state="active", message=True))
            self.assertIsNone(active["pending"])
            self.assertEqual(active["page"]["actions"], [{"id": 2, "label": "Prepare message"}])
            pending = self.call("act", pin=active["pin"], id=2)[REVIEW]
            token = str(uuid.UUID(pending["pending"]["token"]))
            self.assertNotEqual(token, launch["token"])
            self.assertEqual(pending["pending"], dict(token=token, text=REVIEW_TEXT))
            review = dict(id=REVIEW, sha256=spec["sha256"], target=created, **pending["pending"])
            for change in (dict(text="Changed"), dict(target=spec["target"]),
                           dict(target=dict(created, runId=str(uuid.uuid4())))):
                self.call("approve", pin=pending["pin"], review=dict(review, **change), error="review")
            self.call("approve", pin=pending["pin"], review=review, error="consent")
            if outcome == "accepted":
                # A process under the same name must not receive the proposal,
                # even if it retains the session and conversation IDs.
                with self.changed_binding(self.binding(created["name"]), run_id=str(uuid.uuid4())):
                    offline = self.until(lambda s, _: s["status"] == "offline", REVIEW)
                    self.call("approve", pin=offline["pin"], review=review, error="review")
                self.starter_idle(REVIEW)
            self.assertEqual(child_log.read_bytes(), b"")
            self.assertEqual(source_log.read_bytes(), b"")

        with self.supervisor():
            fresh = self.starter_idle(REVIEW)
            self.assertEqual(fresh["pending"], pending["pending"])
            self.call("approve", pin=pending["pin"], review=review, error="stale")
            delivery = self.root / "state/input_receipts" / f"{token}.json"
            self.assertFalse(delivery.exists())
            expected = b""
            if outcome == "accepted":
                # The input writer waits for the private receipt index to be ready.
                receipt_locator.settle(HGS, self.env)
                self.confirm("approve", dict(pin=fresh["pin"], review=review))
                self.wait(lambda: b"\r" in child_log.read_bytes())
                expected = b"\x1b[200~" + REVIEW_TEXT.encode() + b"\x1b[201~\r"
                receipt = json.loads(delivery.read_bytes())
                for key, value in dict(origin="extension", transport="terminal", status="submitted",
                                       request_id=token, name=created["name"], text=REVIEW_TEXT,
                                       extension_session_id=created["sessionId"], run_id=created["runId"],
                                       conversation_id=created["conversationId"]).items():
                    self.assertEqual(receipt[key], value, key)
            elif outcome == "unknown":
                self.confirm("approve", dict(pin=fresh["pin"], review=review), lose_confirmation=True)
            else:
                self.call("reject", pin=fresh["pin"])
            # A terminal submission is enough for the receipt. The scripted
            # child only logs input, so it may still be waiting to acknowledge.
            statuses = {"idle", "busy"} if outcome == "accepted" else {"idle"}
            settled = self.until(lambda s, _: s["status"] in statuses and not s["pending"], REVIEW)
            self.assertEqual(settled["follow"], dict(state="active", message=True, creation=ready["last"]))
            self.assertEqual(settled["last"], dict(token=token, outcome=outcome))
            self.assertEqual(child_log.read_bytes(), expected)

        with self.supervisor():
            restored = self.until(lambda s, _: s["status"] in statuses, REVIEW)
            self.assertEqual(restored["follow"], settled["follow"])
            self.assertEqual(restored["last"], settled["last"])
            self.assertIsNone(restored["pending"])
            for view in (restored["page"], restored["tab"]):
                self.assertEqual(view["actions"], [])
                self.assertEqual(view["rows"][-1], dict(label="Message", value=outcome.title()))
            self.call("approve", pin=fresh["pin"], review=review, error="stale")
            self.call("approve", pin=restored["pin"], review=review, error="review")
            self.call("act", pin=restored["pin"], id=2, error="command")
            revoked = self.call("revoke", pin=restored["pin"])[REVIEW]
            self.assertFalse(revoked["enabled"])
            self.assertEqual(revoked["follow"], restored["follow"])
            self.assertEqual(revoked["last"], restored["last"])
            self.assertEqual(self.call("retire", pin=revoked["pin"]), {})
        self.assertEqual(delivery.exists(), outcome == "accepted")
        self.assertEqual(source_log.read_bytes(), b"")
        self.assertEqual(child_log.read_bytes(), expected)
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 2)
        capture = os.environ.get("ZERUS_REVIEW_CAPTURE")
        if outcome == "accepted" and capture:
            stages = dict(ready=ready, active=active, pending=pending, settled=settled, restored=restored)
            with open(capture, "x") as f:
                json.dump({key: dict(entries=[value]) for key, value in stages.items()}, f)

    def relay_pair(self, service=RELAY, *, reference=False):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, reviewer, target, log, _, _ = self.prepare()
        # The reviewer already holds its own log open. The producer gets a
        # different terminal and log so a misdirected message fails the trial.
        other = self.root / "producer-resident-input-log"
        script = (self.bin / "codex").read_text()
        self.script("codex", script.replace("resident-input-log", other.name))
        name = self.start("codex", "producer-fixture")
        self.wait(other.is_file)
        producer = self.binding(name)
        watched = dict(name=name, sessionId=producer["session_id"], runId=producer["run_id"],
                       conversationId=producer["conversation_id"])
        self.assertNotEqual(producer["pid"], reviewer["pid"])
        example = {RELAY: "relay-desk", LOOP: "review-loop", DESK: "revision-desk"}[service]
        module = self.root / f"{example}.wasm"
        subprocess.run(["sh", test_pause.REPO / "examples" / example / "build.sh", module,
                        *(["--reference"] if reference else [])],
                       check=True, env=self.env, cwd=self.root, timeout=20)
        grants = {"session.observe/1": True, "session.send.review/1": True}
        if service in (LOOP, DESK):
            grants["session.reply/1"] = True
        if service == DESK:
            grants[SECONDARY] = watched
            grants[SNAPSHOT] = True
            grants[COMPARE] = True
        else:
            grants[WATCH] = [watched]
        spec = dict(id=service, module=str(module), sha256=digest(module), target=target, grants=grants)
        return spec, reviewer, producer, log, other

    def relay_sample(self, spec, status="idle"):
        watched, = spec["grants"][WATCH]
        watch = [dict(target=watched, status=status)]
        entry = self.until(lambda s, _: s["status"] == "idle" and s["watch"] == watch, RELAY)
        self.assertEqual(entry["target"], spec["target"])
        self.assertEqual(entry["page"]["rows"][:2], [dict(label="Reviewer", value="Idle"),
                                                     dict(label="Producer", value=status.title())])
        self.assertEqual(entry["tab"], dict(entry["page"], actions=[]))
        return entry

    def handoff(self, spec, ready):
        self.assertIsNone(ready["pending"])
        self.assertEqual(ready["page"]["actions"], [dict(id=1, label="Accept handoff")])
        entry = self.call("act", pin=ready["pin"], id=1)[RELAY]
        token = str(uuid.UUID(entry["pending"]["token"]))
        self.assertEqual(entry["pending"], dict(token=token, text=RELAY_TEXT))
        self.assertFalse(entry["admitted"])
        self.assertEqual(entry["page"]["actions"], [])
        self.assertEqual(entry["tab"], dict(entry["page"], actions=[]))
        self.assertIn(dict(label="Handoff", value="Accepted"), entry["page"]["rows"])
        review = dict(id=RELAY, sha256=spec["sha256"], target=spec["target"],
                      watch=spec["grants"][WATCH], **entry["pending"])
        return entry, review

    def test_relay_requires_distinct_targets_and_fresh_observations(self):
        spec, _, producer, log, other = self.relay_pair()
        watched, = spec["grants"][WATCH]
        replacement = dict(watched, runId=str(uuid.uuid4()))
        extra = [dict(name=f"codex/p/extra-{n}", sessionId=str(uuid.uuid4()),
                      runId=str(uuid.uuid4()), conversationId=str(uuid.uuid4())) for n in range(3)]
        for targets in ([], [spec["target"]], [watched, watched], [watched, *extra]):
            grants = {**spec["grants"], WATCH: targets}
            self.call("install", error="grant", **dict(spec, grants=grants))
        for permission in ("start", "follow", "interrupt"):
            grants = {**spec["grants"], f"session.{permission}.review/1": True}
            self.call("install", error="grant", **dict(spec, grants=grants))
        for targets, error in ((None, "input"), ([list(watched.values())], "input"),
                               ([replacement], "target")):
            grants = {**spec["grants"], WATCH: targets}
            self.call("install", error=error, **dict(spec, grants=grants))
        self.assertEqual(self.call(), {})
        self.call("install", **spec)
        with self.supervisor():
            initial = self.relay_sample(spec)
            with self.changed_binding(producer, run_id=replacement["runId"]):
                offline = self.relay_sample(spec, "offline")
                self.assertEqual(offline["page"]["actions"], [])
                self.call("act", pin=offline["pin"], id=1, error="command")
            fresh = self.relay_sample(spec)
            self.call("act", pin=initial["pin"], id=1, error="stale")
            first, review = self.handoff(spec, fresh)
            for change in (dict(watch=[replacement]), dict(target=watched), dict(text="Changed")):
                self.call("approve", pin=first["pin"], review=dict(review, **change), error="review")
            self.call("approve", pin=first["pin"], review={k: v for k, v in review.items() if k != "watch"},
                      error="review")
            self.call("approve", pin=first["pin"], review=review, error="consent")
            with self.changed_binding(producer, activity="busy", phase="working"):
                busy = self.relay_sample(spec, "busy")
                self.assertIsNone(busy["pending"])
                self.assertEqual(busy["last"], dict(token=review["token"], outcome="refused"))
                self.call("approve", pin=first["pin"], review=review, error="stale")
            second, retry = self.handoff(spec, self.relay_sample(spec))
            self.assertNotEqual(retry["token"], review["token"])
            self.call("approve", pin=second["pin"], review=review, error="review")
        # A gap in observation voids even an offer with two idle sessions.
        with self.supervisor():
            final = self.relay_sample(spec)
            self.assertIsNone(final["pending"])
            self.assertEqual(final["last"], dict(token=retry["token"], outcome="refused"))
            self.assertEqual(final["page"]["actions"], [])
            self.assertEqual([row["value"] for row in final["page"]["rows"][3:5]], ["Refused"] * 2)
            self.call("approve", pin=second["pin"], review=retry, error="stale")
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_relay_lost_confirmation_never_retries(self):
        spec, reviewer, _, log, other = self.relay_pair()
        receipt_locator.settle(HGS, self.env)
        self.call("install", **spec)
        with self.supervisor():
            pending, review = self.handoff(spec, self.relay_sample(spec))
            token = review["token"]
            (self.root / "resident-fixture.json").write_bytes(
                encoded([spec["target"], token, reviewer["pid"]]))
            self.confirm("approve", dict(pin=pending["pin"], review=review), lose_confirmation=True)
        with self.supervisor():
            restored = self.relay_sample(spec)
            self.assertEqual(restored["last"], dict(token=token, outcome="unknown"))
            self.assertIsNone(restored["pending"])
            self.assertEqual(restored["page"]["rows"][3], dict(label="Attempt 1", value="Unknown"))
            self.assertEqual(restored["page"]["actions"], [])
            self.call("approve", pin=pending["pin"], review=review, error="stale")
            self.call("act", pin=restored["pin"], id=1, error="command")
        self.assertFalse((self.root / "state/input_receipts" / f"{token}.json").exists())
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_relay_pass_requires_explicit_decision_after_restart(self):
        self.trial_relay(2, "Passed")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_relay_request_changes_after_restart(self):
        self.trial_relay(3, "Changes requested")

    def trial_relay(self, action, decision):
        spec, reviewer, producer, log, other = self.relay_pair()
        receipt_locator.settle(HGS, self.env)
        self.call("install", **spec)
        with self.supervisor():
            with self.changed_binding(producer, activity="busy", phase="working"):
                working = self.relay_sample(spec, "busy")
                self.assertEqual(working["page"]["actions"], [])
                self.call("act", pin=working["pin"], id=1, error="command")
            ready = self.relay_sample(spec)
            pending, review = self.handoff(spec, ready)
            token = review["token"]
            self.assertEqual(pending["page"]["rows"][3], dict(label="Attempt 1", value="Awaiting review"))
            self.assertEqual(log.read_bytes(), b"")
            self.assertEqual(other.read_bytes(), b"")
            (self.root / "resident-fixture.json").write_bytes(
                encoded([spec["target"], token, reviewer["pid"]]))
            self.confirm("approve", dict(pin=pending["pin"], review=review))
            self.wait(lambda: b"\r" in log.read_bytes())
            expected = b"\x1b[200~" + RELAY_TEXT.encode() + b"\x1b[201~\r"
            self.assertEqual(log.read_bytes(), expected)
            receipt = json.loads((self.root / "state/input_receipts" / f"{token}.json").read_bytes())
            for key, value in dict(origin="extension", status="submitted", request_id=token,
                                   name=reviewer["name"], text=RELAY_TEXT, run_id=reviewer["run_id"],
                                   extension_session_id=reviewer["session_id"],
                                   conversation_id=reviewer["conversation_id"]).items():
                self.assertEqual(receipt[key], value, key)
            self.until(lambda s, _: s["last"] == dict(token=token, outcome="accepted"), RELAY)
        # Let the scripted reviewer acknowledge the submitted input and finish
        # while supervision is down. Neither event constitutes a decision.
        for event in ("UserPromptSubmit", "Stop"):
            self.send_event(reviewer["name"], event, transcript_path=reviewer["transcript"],
                            cwd=str(self.project))
        with self.supervisor():
            submitted = self.relay_sample(spec)
            self.assertIsNone(submitted["pending"])
            self.assertEqual(submitted["last"], dict(token=token, outcome="accepted"))
            self.assertEqual([row["value"] for row in submitted["page"]["rows"][3:]],
                             ["Submitted", "None", "Waiting"])
            self.assertEqual(submitted["page"]["actions"], [dict(id=2, label="Pass review"),
                                                           dict(id=3, label="Request changes")])
            self.call("approve", pin=pending["pin"], review=review, error="stale")
            self.call("act", pin=submitted["pin"], id=1, error="command")
            done = self.call("act", pin=submitted["pin"], id=action)[RELAY]
            self.assertEqual(done["page"]["rows"][-1], dict(label="Decision", value=decision))
            self.assertEqual(done["page"]["actions"], [])
            self.assertEqual(done["page"], done["tab"])
            self.assertEqual(done["last"], submitted["last"])
            self.assertIsNone(done["pending"])
            self.call("act", pin=submitted["pin"], id=action, error="stale")
            self.call("act", pin=done["pin"], id=1, error="command")
        self.assertEqual(log.read_bytes(), expected)
        self.assertEqual(other.read_bytes(), b"")
        capture = os.environ.get("ZERUS_RELAY_CAPTURE")
        if action == 2 and capture:
            stages = dict(working=working, ready=ready, pending=pending, submitted=submitted, done=done)
            with open(capture, "x") as f:
                json.dump({key: dict(entries=[value]) for key, value in stages.items()}, f)

    def scripted_pair(self, service, *, reference=False):
        prefix, marker, _ = test_resident_input.SCRIPT.partition("        while data := os.read(")
        self.assertTrue(marker)
        script = prefix + LOOP_READER.replace("__HGS__", repr(str(HGS)))
        with patch.object(test_resident_input, "SCRIPT", script):
            spec, reviewer, producer, log, other = self.relay_pair(service, reference=reference)
        for record in (reviewer, producer):
            self.wait((self.root / (record["conversation_id"] + ".reply")).is_socket)
        receipt_locator.settle(HGS, self.env)
        return spec, reviewer, producer, log, other

    def install_loop(self):
        spec, reviewer, producer, log, other = self.scripted_pair(LOOP)
        self.call("install", **spec)
        return spec, reviewer, producer, log, other

    def agent_reply(self, record, token, code, *, error="reply"):
        path = self.root / (record["conversation_id"] + ".reply")
        # A fresh abstract address per invocation avoids filesystem cleanup.
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as client:
            client.bind("")
            client.settimeout(10)
            for _ in range(10):
                client.sendto(encoded([token, str(code)]), str(path))
                pid, rc, out, err = json.loads(client.recv(8192))
                self.assertEqual(pid, record["pid"])
                # Only a transient lease or revision race can be retried
                # here. Keep the token, code and caller fixed throughout.
                if rc and json.loads(err).get("error") in ("busy", "stale"):
                    time.sleep(.05)
                    continue
                if error is None:
                    self.assertEqual(rc, 0, err)
                    self.assertEqual(json.loads(out), {"accepted": True})
                else:
                    self.assertEqual(rc, 1, out)
                    self.assertEqual(json.loads(err)["error"], error)
                    self.assertEqual(out, "")
                return
        self.fail("reply lease stayed busy")

    def loop_sample(self, first, second="Not requested"):
        entry = self.until(lambda s, _: s["status"] == s["watch"][0]["status"] == "idle", LOOP)
        self.assertTrue(entry["reply"])
        self.assertIsNone(entry["pending"])
        self.assertEqual(entry["page"]["rows"], [
            dict(label="Reviewer", value="Idle"), dict(label="Producer", value="Idle"),
            dict(label="First review", value=first), dict(label="Second review", value=second)])
        self.assertEqual(entry["tab"], dict(entry["page"], actions=[]))
        return entry

    def loop_offer(self, spec, ready, *, revised=False):
        label = "Request another review" if revised else "Request review"
        self.assertEqual(ready["page"]["actions"], [dict(id=1, label=label)])
        entry = self.call("act", pin=ready["pin"], id=1)[LOOP]
        token = str(uuid.UUID(entry["pending"]["token"]))
        which = "revised" if revised else "latest"
        text = (f"Review the {which} commit. Use code 1 to approve or 2 to request changes."
                f" Reply using hgs extension resident reply {token} CODE")
        self.assertEqual(entry["pending"], dict(token=token, text=text))
        self.assertEqual(entry["page"]["rows"][3 if revised else 2]["value"], "Awaiting confirmation")
        self.assertEqual(entry["page"]["actions"], [])
        review = dict(id=LOOP, sha256=spec["sha256"], target=spec["target"],
                      watch=spec["grants"][WATCH], token=token, text=text)
        self.call("approve", pin=entry["pin"], review=review, error="review")
        return entry, dict(review, reply=True)

    def loop_send(self, reviewer, pending, review, *, lose=False, destination=None, snapshot=None):
        token = review["token"]
        (self.root / "resident-fixture.json").write_bytes(
            encoded([review["target"], token, reviewer["pid"]]))
        request = dict(pin=pending["pin"], review=review)
        outcome = "unknown" if lose else "accepted"
        expected = dict(token=token, outcome=outcome)
        text = review["text"]
        if snapshot:
            request["document"] = snapshot
            expected["snapshotSha256"] = snapshot["sha256"]
            text = snapshot_message(text, snapshot)
        if "compare" in review:
            expected.update(compare=review["compare"], comparison="waiting")
        self.confirm("snapshot" if snapshot else "approve", request, lose_confirmation=lose)
        if review["id"] == DESK:
            expected["recipient"] = review["recipient"]
        self.until(lambda s, _: s["last"] == expected, review["id"])
        if not lose:
            recipient = destination or reviewer
            if review["id"] == DESK:
                receipt = json.loads((self.root / "state/input_receipts" / f"{token}.json").read_bytes())
                for key, value in dict(origin="extension", status="submitted", request_id=token,
                                       name=recipient["name"], text=text, submitted_text=text,
                                       transport="terminal", attachments=[], run_id=recipient["run_id"],
                                       extension_session_id=recipient["session_id"],
                                       conversation_id=recipient["conversation_id"]).items():
                    self.assertEqual(receipt[key], value, key)
            for event in ("UserPromptSubmit", "Stop"):
                self.send_event(recipient["name"], event, transcript_path=recipient["transcript"],
                                cwd=str(self.project))
        return token

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_review_loop_changes_then_approval_from_the_original_recipient(self):
        spec, reviewer, producer, log, other = self.install_loop()
        with self.supervisor():
            ready = self.loop_sample("Not requested")
            pending, review = self.loop_offer(spec, ready)
            self.assertNotIn("compare", pending)
            self.assertNotIn("snapshot", pending)
            self.call("snapshot", pin=pending["pin"], review=review, document=DOCUMENT, error="document")
            first = self.loop_send(reviewer, pending, review)
        # A delivered message and a Stop event are not a result. The next
        # supervisor must recover the outstanding reply from the same run.
        self.agent_reply(reviewer, first, 2, error="paused")
        with self.supervisor():
            submitted = self.loop_sample("Awaiting reply")
            self.assertEqual(submitted["page"]["actions"], [])
            self.assertIsNone(submitted.get("replyCode"))
            # The controller knows all ambient markers and the exact token.
            env = dict(self.env, HGS_SESSION=reviewer["name"], HGS_RUN_ID=reviewer["run_id"],
                       HGS_SESSION_ID=reviewer["session_id"])
            shell = subprocess.run([HGS, "extension", "resident", "reply", first, "2"],
                                   env=env, cwd=self.project, stdin=subprocess.DEVNULL,
                                   capture_output=True, timeout=8)
            self.assertNotEqual(shell.returncode, 0)
            self.assertEqual(json.loads(shell.stderr)["error"], "reply")
            self.agent_reply(producer, first, 2)
            for key in ("run_id", "conversation_id"):
                with self.changed_binding(reviewer, **{key: str(uuid.uuid4())}):
                    self.agent_reply(reviewer, first, 2)
            for code in (0, 65536, "1.5", "01", "+2"):
                self.agent_reply(reviewer, first, code, error="input")
            self.agent_reply(reviewer, first.replace("-", ""), 2, error="input")
            self.agent_reply(reviewer, str(uuid.uuid4()), 2)
            self.loop_sample("Awaiting reply")
            self.agent_reply(reviewer, first, 2, error=None)
            changes = self.loop_sample("Changes requested")
            self.assertEqual(changes["replyCode"], 2)
        with self.supervisor():
            self.loop_sample("Changes requested")
            # Simulate the original caller losing its success response. The
            # guest would reject another event for the same completed round.
            self.agent_reply(reviewer, first, 2, error=None)
            self.agent_reply(reviewer, first, 1)
            self.agent_reply(producer, first, 2)
            same = self.loop_sample("Changes requested")
            self.assertEqual(same["page"], changes["page"])
            pending2, review2 = self.loop_offer(spec, same, revised=True)
            second = self.loop_send(reviewer, pending2, review2)
            self.assertNotEqual(first, second)
            submitted2 = self.loop_sample("Changes requested", "Awaiting reply")
            self.assertIsNone(submitted2.get("replyCode"))
            self.agent_reply(reviewer, first, 2)
            self.agent_reply(reviewer, first, 1)
            self.agent_reply(reviewer, second, 1, error=None)
            approved = self.loop_sample("Changes requested", "Approved")
            self.assertEqual(approved["replyCode"], 1)
            self.assertEqual(approved["page"]["actions"], [])
            revoked = self.call("revoke", pin=approved["pin"])[LOOP]
            self.agent_reply(reviewer, second, 1)
            self.assertEqual(self.call("retire", pin=revoked["pin"]), {})
            self.agent_reply(reviewer, second, 1)
            self.call("install", **spec)
            fresh = self.loop_sample("Not requested")
            self.assertNotEqual(fresh["pin"]["generation"], approved["pin"]["generation"])
            self.agent_reply(reviewer, second, 1)
            self.assertIsNone(self.call()[LOOP].get("replyCode"))
        expected = b"".join(b"\x1b[200~" + r["text"].encode() + b"\x1b[201~\r" for r in (review, review2))
        self.assertEqual(log.read_bytes(), expected)
        self.assertEqual(other.read_bytes(), b"")
        capture = os.environ.get("ZERUS_LOOP_CAPTURE")
        if capture:
            stages = dict(ready=ready, pending=pending, submitted=submitted, changes=changes,
                          pending2=pending2, submitted2=submitted2, approved=approved)
            with open(capture, "x") as f:
                json.dump({key: dict(entries=[value]) for key, value in stages.items()}, f)

    def test_review_loop_pending_message_cannot_receive_a_result(self):
        spec, reviewer, _, log, other = self.install_loop()
        with self.supervisor():
            _, review = self.loop_offer(spec, self.loop_sample("Not requested"))
            self.agent_reply(reviewer, review["token"], 1)
            self.assertIsNone(self.call()[LOOP].get("replyCode"))
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_review_loop_unknown_delivery_cannot_receive_a_result(self):
        spec, reviewer, _, log, other = self.install_loop()
        with self.supervisor():
            pending, review = self.loop_offer(spec, self.loop_sample("Not requested"))
            token = self.loop_send(reviewer, pending, review, lose=True)
        with self.supervisor():
            self.loop_sample("Unknown")
            self.agent_reply(reviewer, token, 1)
            after = self.loop_sample("Unknown")
            self.assertEqual(after["page"]["actions"], [])
            self.assertIsNone(after.get("replyCode"))
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    def desk_sample(self, spec, first, revision="Not requested", second="Not requested",
                    *, action=None, statuses=("idle", "idle")):
        entry = self.until(lambda s, _: (s["status"], s["secondary"]["status"]) == statuses, DESK)
        self.assertEqual(entry["target"], spec["target"])
        self.assertEqual(entry["secondary"], dict(target=spec["grants"][SECONDARY], status=statuses[1]))
        self.assertNotIn("watch", entry)
        self.assertTrue(entry["reply"])
        self.assertTrue(entry["snapshot"])
        self.assertTrue(entry["compare"])
        self.assertIsNone(entry["pending"])
        self.assertEqual(entry["page"], dict(title="Revision desk", rows=[
            dict(label="Reviewer", value=statuses[0].title()),
            dict(label="Producer", value=statuses[1].title()),
            dict(label="First review", value=first), dict(label="Revision", value=revision),
            dict(label="Second review", value=second)],
            actions=[dict(id=action, label=DESK_REQUESTS[action][1])] if action else []))
        self.assertEqual(entry["tab"], dict(entry["page"], actions=[]))
        return entry

    def desk_offer(self, spec, ready, action, *, reference=False):
        recipient, _, prompt = DESK_REQUESTS[action]
        if reference:
            prompt = ("Review the referenced Git tree change from base to commit in your authorized "
                      "local repository. Verify the reference digest and inspect the objects. "
                      "Use code 1 only after review or 2 for changes or unavailable objects.")
        pending = self.call("act", pin=ready["pin"], id=action)[DESK]
        token = str(uuid.UUID(pending["pending"]["token"]))
        text = f"{prompt} Reply using hgs extension resident reply {token} CODE"
        expected = dict(recipient=recipient, token=token, text=text)
        if recipient == "primary":
            expected["compare"] = 1
        self.assertEqual(pending["pending"], expected)
        self.assertFalse(pending["admitted"])
        self.assertEqual(pending["page"]["rows"][action + 1]["value"], "Awaiting confirmation")
        self.assertEqual(pending["page"]["actions"], [])
        secondary = spec["grants"][SECONDARY]
        review = dict(id=DESK, sha256=spec["sha256"], target=spec["target"],
                      secondary=secondary, reply=True, **pending["pending"])
        opposite = "primary" if recipient == "secondary" else "secondary"
        for change in (dict(recipient=opposite), dict(secondary=dict(secondary, runId=str(uuid.uuid4()))),
                       dict(target=secondary, secondary=spec["target"]), dict(reply=False)):
            self.call("approve", pin=pending["pin"], review=dict(review, **change), error="review")
        for missing in ("recipient", "secondary"):
            self.call("approve", pin=pending["pin"], error="review",
                      review={k: v for k, v in review.items() if k != missing})
        if recipient == "primary":
            self.call("approve", pin=pending["pin"], review=review, error="review")
            for downgrade in (dict(review, compare=2), {k: v for k, v in review.items() if k != "compare"}):
                self.call("snapshot", pin=pending["pin"], review=downgrade, document=FIRST, error="review")
            self.call("snapshot", pin=pending["pin"], review=review, document=FIRST, error="consent")
        else:
            self.call("approve", pin=pending["pin"], review=review, error="consent")
        return pending, review

    def test_revision_desk_cannot_send_without_a_comparison_grant(self):
        spec, _, _, log, other = self.scripted_pair(DESK)
        del spec["grants"][COMPARE]
        self.call("install", **spec)
        with self.supervisor():
            ready = self.starter_idle(DESK)
            self.assertNotIn("compare", ready)
            self.call("act", pin=ready["pin"], id=1, error="grant")
            self.assertEqual(self.call()[DESK]["page"], ready["page"])
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    def test_revision_desk_refuses_a_replaced_peer_or_stale_route(self):
        spec, _, producer, log, other = self.scripted_pair(DESK)
        secondary = spec["grants"][SECONDARY]
        for change, error in (({SECONDARY: spec["target"]}, "grant"), ({WATCH: [secondary]}, "grant"),
                              ({"session.reply/1": False}, "grant"), ({"session.send.review/1": False}, "grant"),
                              ({SNAPSHOT: False}, "grant"),
                              ({SECONDARY: dict(secondary, runId=str(uuid.uuid4()))}, "target"),
                              ({SECONDARY: list(secondary.values())}, "input"), ({SECONDARY: None}, "input")):
            self.call("install", error=error, **dict(spec, grants={**spec["grants"], **change}))
        self.assertEqual(self.call(), {})
        self.call("install", **spec)
        with self.supervisor():
            with self.changed_binding(producer, activity="busy", phase="working"):
                busy = self.desk_sample(spec, "Not requested", statuses=("idle", "busy"))
                self.call("act", pin=busy["pin"], id=1, error="command")
            ready = self.desk_sample(spec, "Not requested", action=1)
            pending, review = self.desk_offer(spec, ready, 1)
            with self.changed_binding(producer, run_id=str(uuid.uuid4())):
                refused = self.desk_sample(spec, "Refused", statuses=("idle", "offline"))
                self.assertEqual(refused["last"], dict(token=review["token"], outcome="refused",
                                                       recipient="primary"))
            self.desk_sample(spec, "Refused")
            self.call("approve", pin=pending["pin"], review=review, error="stale")
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(other.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_routes_each_message_and_reply_to_the_original_session(self):
        self.trial_revision_desk(snapshot=False)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_delivers_one_text_snapshot_to_the_producer(self):
        self.trial_revision_desk(snapshot=True)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_refuses_a_mismatched_snapshot_receipt(self):
        self.trial_revision_desk(snapshot=True, changed_receipt=True)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_requires_a_new_review_for_changed_text(self):
        self.trial_revision_desk(snapshot=True, changed_copy=True)

    def check_snapshot_refusals(self, pending, review):
        request = dict(pin=pending["pin"], review=review, document=DOCUMENT)
        self.assertTrue(pending["snapshot"])
        self.call("approve", **request, error="input")
        for change in (dict(sha256="0" * 64), dict(text=SNAPSHOT_TEXT.rstrip())):
            self.call("snapshot", **dict(request, document=dict(DOCUMENT, **change)), error="document")
        for change in (dict(recipient="primary"), dict(token=str(uuid.uuid4()))):
            self.call("snapshot", **dict(request, review=dict(review, **change)), error="review")
        self.call("snapshot", **request, error="consent")
        self.assertFalse((self.root / "state/input_receipts" / f"{review['token']}.json").exists())

    def held_review(self, spec, reviewer, sent):
        token = sent["last"]["token"]
        self.agent_reply(reviewer, token, 1, error=None)
        self.agent_reply(reviewer, token, 2)
        held = self.desk_sample(spec, "Changes requested", "Ready", "Awaiting result")
        self.assertEqual(held["last"], dict(sent["last"], comparison="held"))
        self.assertNotIn("replyCode", held)
        self.call("act", pin=held["pin"], id=3, error="command")
        return held

    def compare_review(self, held, sample):
        request = dict(pin=held["pin"], token=held["last"]["token"], sample=list(sample))
        # Knowing the reviewed bytes does not replace native confirmation.
        self.call("compare", **request, error="consent")
        self.confirm("compare", request)
        self.call("compare", **request, error="stale")

    def export_request(self, entry, folder):
        current = self.call()[DESK]
        self.assertEqual(current, entry)
        last = current["last"]
        return dict(pin=current["pin"], token=last["token"], sha256=last["snapshotSha256"], folder=folder)

    def check_export_refused(self, entry, folder):
        self.confirm("export", self.export_request(entry, folder), export_error="review")
        self.assertEqual(list((self.root / "export").iterdir()), [])
        self.assertEqual(self.call()[DESK], entry)

    def check_journal_refusals(self, state, token, refused):
        # A visible match alone cannot replace the private comparison or
        # accepted message. Restore each row before damaging the next one.
        with closing(sqlite3.connect(state)) as db:
            def replace(query, old, new):
                with db:
                    self.assertEqual(db.execute(query, (new, token, old)).rowcount, 1)

            for query, valid, invalid in (
                    ("UPDATE compared_replies SET disposition=? WHERE token=? AND disposition=?", "matched", "changed"),
                    ("UPDATE journal SET accepted=? WHERE token=? AND accepted=?", 1, 0)):
                replace(query, valid, invalid)
                try:
                    refused()
                finally:
                    replace(query, invalid, valid)

    def check_matching_copy(self, approved, folder, state, source):
        directory = self.root / "export"
        token = approved["last"]["token"]
        sha256 = approved["last"]["snapshotSha256"]
        self.assertEqual(sha256, OTHER["sha256"])
        output = directory / f"zerus-{sha256}.txt"

        def save(*, error=None, kill=None):
            self.confirm("export", self.export_request(approved, folder), export_error=error, export_kill=kill)
            self.assertEqual(self.call()[DESK], approved)

        def complete():
            self.assertEqual(list(directory.iterdir()), [output])
            mode = output.lstat().st_mode
            self.assertTrue(stat.S_ISREG(mode))
            self.assertEqual(stat.S_IMODE(mode), 0o600)
            self.assertEqual(output.read_bytes(), OTHER["text"].encode())

        self.call("export", **self.export_request(approved, folder), error="consent")
        wrong_copy = dict(self.export_request(approved, folder), sha256=FIXED["sha256"])
        self.confirm("export", wrong_copy, export_error="review")
        self.assertEqual(list(directory.iterdir()), [])

        def refused():
            save(error="receipt")
            self.assertEqual(list(directory.iterdir()), [])

        self.check_journal_refusals(state, token, refused)
        receipt = self.root / "state/input_receipts" / f"{token}.json"
        original = receipt.read_bytes()
        altered = original.replace(b"Total 61", b"Total 62")
        self.assertNotEqual(altered, original)
        try:
            receipt.write_bytes(altered)
            save(error="receipt")
        finally:
            receipt.write_bytes(original)
        self.assertEqual(list(directory.iterdir()), [])

        # Replace the chosen folder after its identity was captured. Keep
        # the original open and check both destinations for leaked files.
        old = self.root / "old-export"
        fd = os.open(directory, os.O_DIRECTORY)
        try:
            directory.rename(old)
            directory.mkdir(mode=0o700)
            save(error="destination")
            self.assertEqual(os.listdir(fd), [])
            self.assertEqual(list(directory.iterdir()), [])
        finally:
            os.close(fd)
        directory.rmdir()
        old.rename(directory)

        # Another creator wins the name between selection and publication.
        with output.open("xb") as competing:
            competing.write(b"existing data")
            competing.flush()
            save(error="exists")
            self.assertEqual(output.stat().st_ino, os.fstat(competing.fileno()).st_ino)
            self.assertEqual(output.read_bytes(), b"existing data")
        output.unlink()
        output.symlink_to(source)
        save(error="exists")
        self.assertEqual(output.readlink(), source)
        self.assertEqual(source.read_bytes(), b"North 18\nSouth 42\nTotal 62\n")
        output.unlink()

        save(kill="before")
        self.assertEqual(list(directory.iterdir()), [])
        save(kill="after")
        complete()
        output.unlink()
        save()
        complete()

        # A separate consumer gets just one path and the approved digest.
        consumer = """
import hashlib, pathlib, sys
data = pathlib.Path(sys.argv[1]).read_bytes()
if hashlib.sha256(data).hexdigest() != sys.argv[2]:
    sys.exit("digest mismatch")
label, amount = data.splitlines()[-1].split()
if label != b"Total":
    sys.exit("missing total")
print(int(amount))
"""

        def consume(path):
            return subprocess.run([sys.executable, "-I", "-c", consumer, path, sha256], cwd=directory,
                                  env=self.env, capture_output=True, text=True, timeout=8)

        rejected = consume(source)
        self.assertEqual((rejected.returncode, rejected.stderr.strip()), (1, "digest mismatch"))
        accepted = consume(output)
        self.assertEqual(accepted.returncode, 0, accepted.stderr)
        self.assertEqual(int(accepted.stdout), 61)
        saved = output.stat()
        return dict(token=token, file=output.name, sha256=digest(output), bytes=saved.st_size,
                    mode=f"{stat.S_IMODE(saved.st_mode):04o}", producerTotal=62,
                    consumerTotal=int(accepted.stdout), revision=approved["pin"]["revision"])

    def trial_revision_desk(self, *, snapshot, changed_receipt=False, changed_copy=False):
        if changed_copy:
            maker, checker = self.root / "maker", self.root / "checker"
            for folder in (maker, checker):
                folder.mkdir()
                (folder / "seats.txt").write_text(FIRST["text"])
            source = maker / "seats.txt"
            directory = self.root / "export"
            directory.mkdir(mode=0o700)
            identity = directory.stat()
            destination = dict(path=str(directory), device=identity.st_dev, inode=identity.st_ino)
        spec, reviewer, producer, log, other = self.scripted_pair(DESK)
        self.call("install", **spec)
        with self.supervisor():
            ready = self.desk_sample(spec, "Not requested", action=1)
            review_pending, review = self.desk_offer(spec, ready, 1)
            self.agent_reply(reviewer, review["token"], 2)
            first = self.loop_send(reviewer, review_pending, review, snapshot=FIRST)
            review_sent = self.desk_sample(spec, "Awaiting result")
            self.agent_reply(producer, first, 2)
            self.agent_reply(reviewer, first, 2, error=None)
            changes = self.desk_sample(spec, "Changes requested", action=2)
            self.assertEqual(changes["replyCode"], 2)
            self.assertEqual(changes["last"], dict(review_sent["last"], comparison="skipped"))
            if changed_copy:
                self.check_export_refused(changes, destination)
            self.assertEqual(other.read_bytes(), b"")
            revision_pending, revision = self.desk_offer(spec, changes, 2)
            self.check_snapshot_refusals(revision_pending, revision)
            self.agent_reply(reviewer, first, 2)
            self.agent_reply(producer, revision["token"], 1)
            generation = revision_pending["pin"]["generation"]
            state = self.root / "state/resident-services-v1/services.sqlite3"
            with closing(sqlite3.connect(state)) as db:
                body = json.loads(db.execute("SELECT body FROM services WHERE generation=?",
                                             (generation,)).fetchone()[0])
                self.assertEqual(body["pending"], revision_pending["pending"])
            middle = self.loop_send(reviewer, revision_pending, revision, destination=producer,
                                    snapshot=DOCUMENT if snapshot else None)
            self.assertNotEqual(first, middle)
        # Reconstruct a crash after the secondary terminal write but before
        # its acknowledgement. Keep the actual reservation and terminal
        # receipt. Only the exact secondary receipt proves this submission.
        with closing(sqlite3.connect(state)) as db:
            if snapshot:
                # The reservation binds the chosen text at admission. Never
                # supply the document to the service on restart.
                body = json.loads((self.root / "resident-admitted.json").read_bytes())
                self.assertTrue(body["admitted"])
                self.assertEqual(body["pending"], revision_pending["pending"])
                self.assertNotIn(SNAPSHOT_MARKER, json.dumps(body))
                for (raw,) in db.execute("SELECT body FROM services UNION ALL SELECT review FROM journal"):
                    self.assertNotIn(SNAPSHOT_MARKER.encode(), raw)
            else:
                body["admitted"] = True
                body["pin"]["revision"] += 1
            self.assertEqual(db.execute("UPDATE services SET body=? WHERE generation=?",
                                        (encoded(body), generation)).rowcount, 1)
            self.assertEqual(db.execute("UPDATE journal SET accepted=0 WHERE token=? AND accepted=1",
                                        (middle,)).rowcount, 1)
            db.commit()
        def terminal_bytes(text):
            return b"\x1b[200~" + text.encode() + b"\x1b[201~\r"

        sent = snapshot_message(revision["text"]) if snapshot else revision["text"]
        reviewer_bytes = terminal_bytes(snapshot_message(review["text"], FIRST))
        if changed_receipt:
            # Same request ID, recipient and digest field, but the message
            # in the receipt no longer carries the selected text.
            path = self.root / "state/input_receipts" / f"{middle}.json"
            receipt = json.loads(path.read_bytes())
            receipt.update(text=revision["text"], submitted_text=revision["text"])
            path.write_bytes(encoded(receipt))
            with self.supervisor():
                unknown = self.desk_sample(spec, "Changes requested", "Unknown")
                self.assertEqual(unknown["last"], dict(token=middle, recipient="secondary", outcome="unknown"))
                self.agent_reply(producer, middle, 1)
            self.assertEqual(log.read_bytes(), reviewer_bytes)
            self.assertEqual(other.read_bytes(), terminal_bytes(sent))
            return
        # A new supervisor must recover the secondary destination, even
        # though the original primary is still live and knows both tokens.
        with self.supervisor():
            revision_sent = self.desk_sample(spec, "Changes requested", "Awaiting reply")
            self.assertIsNone(revision_sent.get("replyCode"))
            expected = dict(token=middle, recipient="secondary", outcome="accepted")
            if snapshot:
                expected["snapshotSha256"] = DOCUMENT["sha256"]
                self.call("snapshot", pin=revision_pending["pin"], review=revision,
                          document=DOCUMENT, error="stale")
            self.assertEqual(revision_sent["last"], expected)
            self.agent_reply(reviewer, first, 2)
            self.agent_reply(reviewer, middle, 1)
            # Changing even the other endpoint must not let an answer
            # advance the workflow for a replacement reviewer.
            with self.changed_binding(reviewer, run_id=str(uuid.uuid4())):
                self.agent_reply(producer, middle, 1)
            for key in ("run_id", "conversation_id"):
                with self.changed_binding(producer, **{key: str(uuid.uuid4())}):
                    self.agent_reply(producer, middle, 1)
            self.desk_sample(spec, "Changes requested", "Awaiting reply")
            self.agent_reply(producer, middle, 1, error=None)
            revised = self.desk_sample(spec, "Changes requested", "Ready", action=3)
            self.assertEqual(revised["replyCode"], 1)
        with self.supervisor():
            self.agent_reply(producer, middle, 1, error=None)
            self.agent_reply(producer, middle, 2)
            self.agent_reply(reviewer, middle, 1)
            same = self.desk_sample(spec, "Changes requested", "Ready", action=3)
            self.assertEqual(same["page"], revised["page"])
            final_pending, final = self.desk_offer(spec, same, 3)
            if changed_copy:
                self.wait(lambda: source.read_bytes() == FIXED["text"].encode())
            last = self.loop_send(reviewer, final_pending, final, snapshot=FIXED)
            reviewer_bytes += terminal_bytes(snapshot_message(final["text"], FIXED))
            self.assertEqual(len({first, middle, last}), 3)
            final_sent = self.desk_sample(spec, "Changes requested", "Ready", "Awaiting result")
            self.assertIsNone(final_sent.get("replyCode"))
            self.agent_reply(producer, middle, 1)
            self.agent_reply(producer, last, 1)
            self.agent_reply(reviewer, first, 1)
            if changed_copy:
                # The producer edits after the reviewer received 60 but
                # before its approval arrives. The reviewer keeps its copy.
                copy = checker / (FIXED["sha256"] + ".txt")
                self.wait(lambda: copy.is_file() and copy.read_bytes() == source.read_bytes())
                source.write_text(OTHER["text"])
                self.assertEqual(copy.read_bytes(), FIXED["text"].encode())
            held = self.held_review(spec, reviewer, final_sent)

        with self.supervisor():
            # A restart or a lost reply acknowledgement cannot release code 1.
            resumed = self.held_review(spec, reviewer, final_sent)
            self.assertEqual(resumed["last"], held["last"])
            extra = {}
            if changed_copy:
                self.check_export_refused(resumed, destination)
                self.compare_review(resumed, source.read_bytes())
                self.agent_reply(reviewer, last, 1, error=None)
                self.agent_reply(reviewer, last, 2)
                changed = self.desk_sample(spec, "Changes requested", "Ready", "Changed", action=3)
                self.assertEqual(changed["last"], dict(held["last"], comparison="changed"))
                self.assertNotIn("replyCode", changed)
                self.check_export_refused(changed, destination)
                self.assertEqual(log.read_bytes(), reviewer_bytes)
                retry_pending, retry = self.desk_offer(spec, changed, 3)
                current = document(source.read_text())
                self.assertEqual(current, OTHER)
                # The scripted reviewer approves 61 only on a fresh token.
                # The service proves byte identity, never arithmetic correctness.
                new_token = self.loop_send(reviewer, retry_pending, retry, snapshot=current)
                self.assertNotIn(new_token, (first, middle, last))
                reviewer_bytes += terminal_bytes(snapshot_message(retry["text"], current))
                received = checker / (OTHER["sha256"] + ".txt")
                self.wait(lambda: received.is_file() and received.read_bytes() == source.read_bytes())
                self.assertEqual((checker / "seats.txt").read_text(), FIRST["text"])
                self.agent_reply(reviewer, last, 1)
                retried = self.desk_sample(spec, "Changes requested", "Ready", "Awaiting result")
                resumed = self.held_review(spec, reviewer, retried)
                extra = dict(changed=changed, retryPending=retry_pending, retrySent=retried, retryHeld=resumed)
            self.compare_review(resumed, source.read_bytes() if changed_copy else FIXED["text"].encode())
            self.agent_reply(reviewer, resumed["last"]["token"], 1, error=None)
            self.agent_reply(reviewer, resumed["last"]["token"], 2)
            approved = self.desk_sample(spec, "Changes requested", "Ready", "Approved for sent copy")
            self.assertEqual(approved["replyCode"], 1)
            self.assertEqual(approved["last"], dict(resumed["last"], comparison="matched"))
            if changed_copy:
                source.write_text("North 18\nSouth 42\nTotal 62\n")
                received.unlink()
                exported = self.check_matching_copy(approved, destination, state, source)

        with closing(sqlite3.connect(state)) as db:
            for (raw,) in db.execute("SELECT body FROM services UNION ALL SELECT review FROM journal"):
                self.assertNotIn(b"North 18", raw)
                self.assertNotIn(SNAPSHOT_MARKER.encode(), raw)
        self.assertEqual(log.read_bytes(), reviewer_bytes)
        self.assertEqual(other.read_bytes(), terminal_bytes(sent))
        capture = os.environ.get("ZERUS_COMPARE_CAPTURE" if changed_copy else
                                 "ZERUS_SNAPSHOT_CAPTURE" if snapshot else "ZERUS_DESK_CAPTURE")
        if capture:
            stages = dict(ready=ready, reviewPending=review_pending, reviewSent=review_sent, changes=changes,
                          revisionPending=revision_pending, revisionSent=revision_sent, revised=revised,
                          finalPending=final_pending, finalSent=final_sent, held=held, **extra, approved=approved)
            with open(capture, "x") as f:
                json.dump({key: dict(entries=[value]) for key, value in stages.items()}, f)
            if changed_copy:
                report = Path(capture)
                with report.with_name(f"{report.stem}-export.json").open("x") as f:
                    json.dump(exported, f)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_prepares_the_matched_git_commit(self):
        self.trial_git_commit(reference=False)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_revision_desk_reviews_large_change_by_reference(self):
        self.trial_git_commit(reference=True)

    def trial_git_commit(self, *, reference):
        mode = ["--reference"] if reference else []
        self.isolate_git()
        (self.bin / "hgs").symlink_to(HGS)
        # Neither scripted session works in the operator's Git repository.
        repo = self.root / "report with spaces"
        repo.mkdir()

        def git(*args):
            return self.git(*args, cwd=repo)

        ref = "refs/heads/main"
        heading, seats = repo / "heading.txt", repo / "seats.txt"
        git("init", "--object-format=sha1", "-b", "main")
        heading.write_text("Seats\n")
        seats.write_text(FIXED["text"])
        git("add", "heading.txt", "seats.txt")
        git("commit", "-m", "Original report")
        base = git("rev-parse", ref)
        git("switch", "-c", "candidate")
        heading.write_text("Seats by region\n")
        updated = "North 18\nSouth 43\nTotal 61\n"
        seats.write_text(updated)
        if reference:
            report = repo / "report.txt"
            payload = b"Private object payload\n" * 50000
            report.write_bytes(payload)
            git("add", "report.txt")
        git("commit", "-am", "Update the seat report")
        candidate = git("rev-parse", "HEAD")
        tree = git("rev-parse", "HEAD^{tree}")
        sibling = git("commit-tree", tree, "-p", base, "-m", "Different message")
        git("switch", "main")
        heading.write_text("Local staged heading\n")
        git("add", "heading.txt")
        seats.write_text("Local draft\n")

        def checkout():
            return (git("symbolic-ref", "HEAD"), git("rev-parse", ref), git("ls-files", "--stage"),
                    heading.read_bytes(), seats.read_bytes())

        original = checkout()
        companion = test_pause.REPO / "examples/revision-desk/git_review.py"

        def run(*args, refuse=False):
            result = subprocess.run([sys.executable, "-B", "-I", companion, *args], cwd=repo, env=self.env,
                                    stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
            self.assertEqual(result.returncode, 1 if refuse else 0, (args, result.stderr, result.stdout))
            if refuse:
                self.assertEqual(result.stdout, b"")
            return result.stdout

        raw = run("packet", ref, candidate, *mode)
        packet = json.loads(raw)
        self.assertEqual((packet["base"], packet["commit"], packet["tree"]), (base, candidate, tree))
        snapshot = document(raw.decode("utf-8"))
        if reference:
            self.assertLessEqual(len(raw), 1024)
            self.assertNotIn(b"Private object payload", raw)
            run("packet", ref, candidate, refuse=True)
        spec, reviewer, _, log, other = self.scripted_pair(DESK, reference=reference)
        self.call("install", **spec)
        with self.supervisor():
            ready = self.desk_sample(spec, "Not requested", action=1)
            pending, review = self.desk_offer(spec, ready, 1, reference=reference)
            # Retain exactly the request and document chosen before submission.
            token = pending["pending"]["token"]
            module = pending["sha256"]
            generation = pending["pin"]["generation"]
            sha256 = snapshot["sha256"]
            result_ref = f"refs/revision-desk/{token}"

            def verify(op, *, commit=candidate, request=token, expected=sha256,
                       installed=module, instance=generation, refuse=False):
                args = [op, ref, commit, "--module-sha256", installed, "--generation", instance,
                        "--token", request, *mode]
                if op == "prepare":
                    args += ["--expect-sha256", expected]
                output = run(*args, refuse=refuse)
                if not refuse:
                    return json.loads(output)

            self.loop_send(reviewer, pending, review, snapshot=snapshot)
            sent = self.desk_sample(spec, "Awaiting result")
            if reference:
                # The local reader has independent repository access. This
                # verifies availability, never a claim of human inspection.
                read = json.loads(run("inspect-reference", ref, candidate, "--expect-sha256", sha256))
                self.assertEqual(read, dict(packet, status="available", sha256=sha256))
                run("inspect-reference", ref, sibling, "--expect-sha256", sha256, refuse=True)
                self.assertEqual(git("cat-file", "-s", candidate + ":report.txt"), str(len(payload)))
            self.agent_reply(reviewer, token, 1, error=None)
            held = self.desk_sample(spec, "Awaiting result")
            self.assertEqual(held["last"], dict(sent["last"], comparison="held"))
            self.assertNotIn("replyCode", held)
            verify("check", refuse=True)
            verify("prepare", refuse=True)
            self.compare_review(held, raw)
            approved = self.desk_sample(spec, "Approved for reference" if reference else "Approved for sent copy")
            self.assertEqual(approved["replyCode"], 1)
            self.assertEqual(approved["last"], dict(held["last"], comparison="matched"))

            def refused():
                self.assertEqual(self.call()[DESK], approved)
                verify("check", refuse=True)

            state = self.root / "state/resident-services-v1/services.sqlite3"
            self.check_journal_refusals(state, token, refused)
            receipt = self.root / "state/input_receipts" / f"{token}.json"
            hidden = receipt.rename(self.root / "missing-receipt.json")
            try:
                refused()
            finally:
                hidden.rename(receipt)

            verify("check", request=str(uuid.uuid4()), refuse=True)
            verify("check", instance=str(uuid.uuid4()), refuse=True)
            verify("check", installed="0" * 64, refuse=True)
            # The other direct child has the same tree and a different message.
            changed = run("packet", ref, sibling, *mode)
            verify("check", commit=sibling, refuse=True)
            verify("prepare", commit=sibling, expected=hashlib.sha256(changed).hexdigest(), refuse=True)
            verify("prepare", expected="0" * 64, refuse=True)
            checked = verify("check")
            self.assertEqual((checked["status"], checked["resultRef"]), ("checked", result_ref))
            self.assertEqual(git("for-each-ref", "refs/revision-desk"), "")
            self.assertEqual(checkout(), original)

            # Another writer claims the name after the operator's check.
            git("update-ref", result_ref, base, "")
            verify("prepare", refuse=True)
            self.assertEqual(git("rev-parse", result_ref), base)
            git("update-ref", "-d", result_ref, base)
            prepared = verify("prepare")
            self.assertEqual((prepared["status"], prepared["resultRef"]), ("prepared", result_ref))
            self.assertEqual(git("rev-parse", result_ref), candidate)
            self.assertEqual(git("show", result_ref + ":seats.txt"), updated.strip())
            self.assertEqual(git("show", result_ref + ":heading.txt"), "Seats by region")
            self.assertFalse(self.call("revoke", pin=approved["pin"])[DESK]["enabled"])
            verify("check", refuse=True)

        self.assertEqual(checkout(), original)
        self.assertEqual(git("rev-parse", result_ref), candidate)
        message = snapshot_message(review["text"], snapshot)
        self.assertEqual(log.read_bytes(), b"\x1b[200~" + message.encode() + b"\x1b[201~\r")
        self.assertEqual(other.read_bytes(), b"")
        capture = os.environ.get("ZERUS_REFERENCE_CAPTURE" if reference else "ZERUS_TREE_CAPTURE")
        if capture:
            stages = dict(pending=pending, held=held, approved=approved)
            report = {key: dict(entries=[value]) for key, value in stages.items()}
            with open(capture, "x") as f:
                json.dump(dict(report, packet=packet, check=checked, prepare=prepared), f)

    def interrupt_source(self, *, grant=True):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        name, record, target, log, _, save = self.prepare()
        receipt_locator.settle(HGS, self.env)
        module = self.root / "turn-control.wasm"
        subprocess.run(["sh", test_pause.REPO / "examples/turn-control/build.sh", module],
                       check=True, env=self.env, cwd=self.root, timeout=20)
        spec = dict(id=TURN, module=str(module), sha256=digest(module), target=target,
                    grants={"session.observe/1": True, "session.send.review/1": False,
                            "session.interrupt.review/1": grant})
        self.call("install", **spec)
        self.assertEqual(name, target["name"])
        return spec, record, log, save

    def assert_interrupt_view(self, entry, status, outcome):
        for surface in (entry["page"], entry["tab"]):
            self.assertEqual(surface["title"], "Turn control")
            self.assertEqual(surface["rows"], [dict(label="Session", value=status),
                                               dict(label="Interruption", value=outcome)])
        self.assertEqual(entry["tab"]["actions"], [])

    def interrupt_offer(self, spec, ready, turn):
        self.assertEqual(ready["page"]["actions"], [dict(id=1, label="Prepare interruption")])
        pending = self.call("act", pin=ready["pin"], id=1)[TURN]
        token = str(uuid.UUID(pending["pending"]["token"]))
        self.assertEqual(pending["pending"], dict(token=token, text=TURN_REASON, interrupt=str(turn)))
        self.assertFalse(pending["admitted"])
        self.assert_interrupt_view(pending, "Busy", "Awaiting review")
        review = dict(id=TURN, sha256=spec["sha256"], target=spec["target"], **pending["pending"])
        return pending, review

    def confirm_interrupt(self, record, entry, review, *, lose_confirmation=False):
        (self.root / "resident-fixture.json").write_bytes(
            encoded([review["target"], review["token"], record["pid"]]))
        self.confirm("interrupt", dict(pin=entry["pin"], review=review), lose_confirmation=lose_confirmation)

    def test_resident_interrupt_requires_separate_grant(self):
        _, record, log, save = self.interrupt_source(grant=False)
        save(dict(record, activity="busy", phase="working", main_done=False, turn_started=TURN_STARTED))
        with self.supervisor():
            observed = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assert_interrupt_view(observed, "Busy", "None")
            self.assertEqual(observed["page"]["actions"], [])
            self.call("act", pin=observed["pin"], id=1, error="command")
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_resident_interrupt_refuses_new_native_queue(self):
        self.trial_resident_interrupt_refusal(queued=True)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_resident_interrupt_refuses_visible_follow_up(self):
        screen = r"• Queued follow-up inputs\r\n  ↳ Private fixture only\r\n› "
        with patch.object(test_resident_input, "SCRIPT", test_resident_input.SCRIPT.replace("› ", screen)):
            self.trial_resident_interrupt_refusal(queued=False)

    def trial_resident_interrupt_refusal(self, *, queued):
        spec, record, log, save = self.interrupt_source()
        save(dict(record, activity="busy", phase="working", main_done=False, turn_started=TURN_STARTED))
        with self.supervisor():
            ready = self.until(lambda s, _: s["status"] == "busy", TURN)
            pending, review = self.interrupt_offer(spec, ready, TURN_STARTED)
            if queued:
                # The native queue can change before the panel redraws.
                queue = self.root / ".codex" / "queue_1.sqlite"
                with closing(sqlite3.connect(queue)) as db:
                    db.execute("CREATE TABLE queued_items(id TEXT PRIMARY KEY, thread_id TEXT, queue_order INTEGER)")
                    db.execute("INSERT INTO queued_items VALUES(?,?,0)",
                               (str(uuid.uuid4()), record["conversation_id"]))
                    db.commit()
            # The Rust fixture calls the native writer and requires a
            # pre-delivery refusal. It leaves settlement to the real CLI.
            with patch.dict(self.env, RESIDENT_FIXTURE_PHASE="refuse"):
                self.confirm_interrupt(record, pending, review)
            self.assertFalse((self.root / "state/interrupt_receipts" / (review["token"] + ".json")).exists())
            self.call("reject", pin=pending["pin"])
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_resident_interrupt_preserves_background_job(self):
        # A separate process group gives the scripted agent real background
        # work. Its pipe closes automatically when the private script exits.
        background = '''    job = subprocess.Popen([sys.executable, "-c", "import os; os.read(0, 1)"],
                           stdin=subprocess.PIPE, start_new_session=True)
    (home / "worker-pid").write_text(str(job.pid))
'''
        script = test_resident_input.SCRIPT.replace("    tty.setraw(0)", background + "    tty.setraw(0)")
        with patch.object(test_resident_input, "SCRIPT", script):
            spec, record, log, save = self.interrupt_source()
        pid = int((self.root / "worker-pid").read_text())
        with self.supervisor():
            only_job = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assertEqual(only_job["page"]["actions"], [])
            self.call("act", pin=only_job["pin"], id=1, error="command")
            save(dict(record, activity="busy", phase="working", main_done=False, turn_started=TURN_STARTED))
            ready = self.until(lambda s, _: s["page"]["actions"], TURN)
            pending, review = self.interrupt_offer(spec, ready, TURN_STARTED)
            self.confirm_interrupt(record, pending, review)
            submitted = self.until(lambda s, _: s["status"] == "busy" and not s["pending"], TURN)
            self.assertEqual(submitted["last"]["outcome"], "accepted")
            self.wait(lambda: log.read_bytes())
            save(record)
        with self.supervisor():
            after = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assertEqual(after["page"]["actions"], [])
            self.assertEqual(after["last"], submitted["last"])
            self.assertEqual(os.getpgid(pid), pid)
            state, parent, *_ = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()
            self.assertNotEqual(state, "Z")
            self.assertEqual(int(parent), record["pid"])
            self.assertEqual(log.read_bytes(), b"\x1b")

    def test_resident_interrupt_stale_turn_run_and_decline(self):
        spec, record, log, save = self.interrupt_source()
        working = dict(record, activity="busy", phase="working", main_done=False)
        with self.supervisor():
            idle = self.until(lambda s, _: s["status"] == "idle", TURN)
            self.assertEqual(idle["page"]["actions"], [])
            save(dict(working, turn_started=TURN_STARTED))
            first = self.until(lambda s, _: s["status"] == "busy", TURN)
            # A different busy turn can replace the original between polls.
            second = TURN_STARTED + .25
            save(dict(working, turn_started=second))
            ready = self.until(lambda s, _: s["status"] == "busy" and s["pin"] != first["pin"], TURN)
            self.call("act", pin=first["pin"], id=1, error="stale")
            pending, review = self.interrupt_offer(spec, ready, second)
            third = second + 1
            save(dict(working, turn_started=third))
            fresh = self.until(lambda s, _: s["status"] == "busy" and not s["pending"], TURN)
            self.assertEqual(fresh["last"], dict(token=review["token"], outcome="refused",
                                                 interrupt=str(second)))
            self.call("interrupt", pin=pending["pin"], review=review, error="stale")
            pending, review = self.interrupt_offer(spec, fresh, third)
            declined = self.call("reject", pin=pending["pin"])[TURN]
            self.assertEqual(declined["last"], dict(token=review["token"], outcome="refused",
                                                    interrupt=str(third)))
            same = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assert_interrupt_view(same, "Busy", "Refused")
            self.assertEqual(same["page"]["actions"], [])
            self.call("act", pin=same["pin"], id=1, error="command")
            # Declining one proposal still permits a fresh request on a later turn.
            fourth = third + 1
            save(dict(working, turn_started=fourth))
            later = self.until(lambda s, _: s["status"] == "busy" and s["page"]["actions"], TURN)
            pending, review = self.interrupt_offer(spec, later, fourth)
            try:
                save(dict(working, turn_started=fourth, run_id=str(uuid.uuid4())))
                lost = self.until(lambda s, _: s["status"] == "offline" and not s["pending"], TURN)
                self.assertEqual(lost["last"], dict(token=review["token"], outcome="refused",
                                                   interrupt=str(fourth)))
                self.call("interrupt", pin=pending["pin"], review=review, error="stale")
            finally:
                save(record)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_resident_interrupt_submits_once_and_keeps_session(self):
        self.trial_resident_interrupt(lose_confirmation=False)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_resident_interrupt_lost_confirmation_never_replays(self):
        self.trial_resident_interrupt(lose_confirmation=True)

    def trial_resident_interrupt(self, *, lose_confirmation):
        spec, record, log, save = self.interrupt_source()
        target = spec["target"]
        save(dict(record, activity="busy", phase="working", main_done=False, turn_started=TURN_STARTED))
        with self.supervisor():
            ready = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assert_interrupt_view(ready, "Busy", "None")
            pending, review = self.interrupt_offer(spec, ready, TURN_STARTED)
            for change in (dict(interrupt="1793000000.75"), dict(text="Changed"),
                           dict(target=dict(target, conversationId=str(uuid.uuid4())))):
                self.call("interrupt", pin=pending["pin"], review=dict(review, **change), error="review")
            self.call("approve", pin=pending["pin"], review=review, error="review")
            self.call("interrupt", pin=pending["pin"], review=review, error="consent")
            self.assertEqual(log.read_bytes(), b"")

        with self.supervisor():
            restored = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assertEqual(restored["pending"], pending["pending"])
            self.call("interrupt", pin=pending["pin"], review=review, error="stale")
            token = review["token"]
            self.confirm_interrupt(record, restored, review, lose_confirmation=lose_confirmation)
            submitted = self.until(lambda s, _: s["status"] == "busy" and not s["pending"], TURN)
            outcome = "unknown" if lose_confirmation else "accepted"
            self.assertEqual(submitted["last"], dict(token=token, outcome=outcome, interrupt=str(TURN_STARTED)))
            label = "Unknown" if lose_confirmation else "Submitted"
            self.assert_interrupt_view(submitted, "Busy", label)
            self.assertEqual(submitted["page"]["actions"], [])
            receipt = self.root / "state/interrupt_receipts" / f"{token}.json"
            self.assertEqual(receipt.exists(), not lose_confirmation)
            if not lose_confirmation:
                self.wait(lambda: log.read_bytes())
                data = json.loads(receipt.read_bytes())
                for key, value in dict(origin="extension", status="submitted", request_id=token,
                                       name=target["name"], extension_session_id=target["sessionId"],
                                       run_id=target["runId"], conversation_id=target["conversationId"],
                                       turn_started=str(TURN_STARTED)).items():
                    self.assertEqual(data[key], value, key)
            self.call("interrupt", pin=restored["pin"], review=review, error="stale")

        # A submitted Escape does not tell us the turn ended. The raw scripted
        # terminal only logs bytes. Publish completion separately after restart.
        with self.supervisor():
            resumed = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assertEqual(resumed["last"], submitted["last"])
            self.assertEqual(resumed["page"]["actions"], [])
            self.assertEqual(log.read_bytes(), b"" if lose_confirmation else b"\x1b")
            current = self.binding(target["name"])
            self.assertEqual(current["pid"], record["pid"])
            self.assertEqual(current["run_id"], target["runId"])
            self.t("has-session", "-t", "=" + target["name"])
            save(record)
            idle = self.until(lambda s, _: s["status"] == "idle", TURN)
            self.assert_interrupt_view(idle, "Idle", label)
            self.assertEqual(idle["last"], submitted["last"])
            save(dict(record, activity="busy", phase="working", main_done=False, turn_started=TURN_STARTED + 1))
            later = self.until(lambda s, _: s["status"] == "busy", TURN)
            self.assertEqual(bool(later["page"]["actions"]), not lose_confirmation)
            revoked = self.call("revoke", pin=later["pin"])[TURN]
            self.assertEqual(self.call("retire", pin=revoked["pin"]), {})
        self.assertEqual(log.read_bytes(), b"" if lose_confirmation else b"\x1b")
        capture = os.environ.get("ZERUS_INTERRUPT_CAPTURE")
        if capture and not lose_confirmation:
            stages = dict(ready=ready, pending=pending, restored=restored, submitted=submitted, idle=idle)
            with open(capture, "x") as f:
                json.dump({key: dict(entries=[value]) for key, value in stages.items()}, f)

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_recovered_creation_cannot_authorize_a_resumed_process(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, _ = self.prepare()
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            token = request["review"]["token"]
            (self.root / "resident-fixture.json").write_bytes(encoded([target, token, record["pid"]]))
            self.confirm("start", request)
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
        created = ready["follow"]["target"]
        new = self.binding(created["name"])
        state = self.root / "state"
        marker = json.loads((state / "launches" / (new["launch_id"] + ".json")).read_bytes())
        self.assertEqual(marker["initial_run_id"], created["runId"])
        self.assertEqual(marker["session_id"], created["sessionId"])
        # A resume carries forward launch, session, name and conversation.
        # The new process cannot receive an old offer after a service restart.
        with self.changed_binding(new, run_id=str(uuid.uuid4()), startup_kind="resume",
                                  expected_id=created["conversationId"]):
            with self.supervisor():
                current = self.starter_idle()
                self.assertNotIn("follow", current)
                self.assertEqual(current["target"], target)
                self.assertEqual(current["last"], ready["last"])
                self.call("follow", pin=current["pin"], review=dict(
                    id=STARTER, sha256=spec["sha256"], target=target, token=token,
                    created=created), error="review")
        self.assertEqual(log.read_bytes(), b"")

    def shift_spec(self, target, *, trap_on_observation=False):
        source = test_pause.REPO / "examples/shift-service"
        script = source / "build.sh"
        if trap_on_observation:
            # Run the real initializer, then trap inside the guest on observation.
            # Keep the byte ABI, module checks and supervisor unchanged.
            script = shutil.copy(script, self.root)
            shutil.copy(source / "shift.c", self.root / "original.c")
            (self.root / "shift.c").write_text("""
#define zerus_step_v1 shift_step
#include "original.c"
#undef zerus_step_v1
int zerus_step_v1(const uint8_t *input, uint32_t length, char *output, uint32_t capacity) {
    if (length >= 16 && le32(input + 4) == OBSERVE)
        __builtin_trap();
    return shift_step(input, length, output, capacity);
}
""")
        shift = self.root / "shift.wasm"
        subprocess.run(["sh", script, shift], check=True, env=self.env, cwd=self.root, timeout=20)
        return dict(id="broken.observer" if trap_on_observation else "shift.desk",
                    module=str(shift), sha256=digest(shift), target=target,
                    grants={"session.observe/1": True, "session.send.review/1": not trap_on_observation})

    def test_coexistence_keeps_proposals_and_restart_rules_separate(self):
        before = digest(HGS)
        spec, _, _, reviewer, producer = self.relay_pair(DESK)
        shift = self.shift_spec(spec["target"])
        self.call("install", **spec)
        self.call("install", **shift)
        with self.supervisor():
            waiting = self.until(lambda s, _: s["pending"])
            ready = self.desk_sample(spec, "Not requested", action=1)
            desk = self.call("act", pin=ready["pin"], id=1)[DESK]
            self.assertNotEqual(desk["pending"]["token"], waiting["pending"]["token"])
            # Use a valid Shift desk review with only the other service's token.
            review = dict(id=shift["id"], sha256=shift["sha256"], target=shift["target"],
                          text=waiting["pending"]["text"], token=desk["pending"]["token"])
            self.call("approve", pin=waiting["pin"], review=review, error="review")

            # Reinstall the same Shift desk module on the same target while
            # Revision desk still has a request awaiting confirmation.
            revoked = self.call("revoke", pin=waiting["pin"])
            self.assertEqual(revoked[DESK]["pending"], desk["pending"])
            remaining = self.call("retire", pin=revoked["shift.desk"]["pin"])
            self.assertEqual(set(remaining), {DESK})
            replacement = self.call("install", **shift)["shift.desk"]
            self.assertNotEqual(replacement["pin"]["generation"], waiting["pin"]["generation"])
            self.call("reject", pin=waiting["pin"], error="stale")
            new = self.until(lambda s, _: s["pending"])
            self.assertNotEqual(new["pending"]["token"], waiting["pending"]["token"])
            self.assertIsNone(new["last"])
            self.assertEqual(self.call()[DESK]["pending"], desk["pending"])

        with self.supervisor():
            # Only the single-target proposal survives an observation gap.
            resumed = self.until(lambda s, _: s["status"] == "idle" and s["pin"] != new["pin"])
            self.assertEqual(resumed["pending"], new["pending"])
            refused = self.desk_sample(spec, "Refused")
            self.assertEqual(refused["last"], dict(token=desk["pending"]["token"], outcome="refused",
                                                   recipient="primary"))
            self.call("reject", pin=desk["pin"], error="stale")
            self.call("reject", pin=resumed["pin"])
            rejected = self.until(lambda s, _: s["last"] and s["status"] == "idle")
            self.assertEqual(rejected["last"], dict(token=new["pending"]["token"], outcome="refused"))
            self.call("act", pin=rejected["pin"], id=3)
            retry = self.until(lambda s, _: s["pending"])
            self.assertNotEqual(retry["pending"]["token"], resumed["pending"]["token"])
            self.assertEqual(retry["page"]["rows"][-1]["value"], "Refused")
            self.assertEqual(self.call()[DESK]["last"], refused["last"])
            revoked = self.call("revoke", pin=refused["pin"])
            remaining = self.call("retire", pin=revoked[DESK]["pin"])
            self.assertEqual(remaining["shift.desk"]["pending"], retry["pending"])
        self.assertEqual((reviewer.read_bytes(), producer.read_bytes()), (b"", b""))
        self.assertEqual(digest(HGS), before)

    def test_coexistence_isolates_a_guest_trap_across_restart(self):
        spec, _, _, reviewer, producer = self.relay_pair(DESK)
        broken = self.shift_spec(spec["target"], trap_on_observation=True)
        self.call("install", **spec)
        self.call("install", **broken)
        with self.supervisor():
            self.wait(lambda: self.call()[broken["id"]]["status"] == "fault")
            fault = self.call()[broken["id"]]
            self.assertTrue(fault["enabled"])
            self.assertIsNone(fault["pending"])
            self.wait(lambda: self.call()[DESK]["status"] == "idle")
            desk = self.call("act", pin=self.call()[DESK]["pin"], id=1)[DESK]
            self.assertIsNotNone(desk["pending"])
            self.assertEqual(self.call()[broken["id"]], fault)

        with self.supervisor():
            self.wait(lambda: self.call()[DESK]["last"] is not None)
            resumed = self.call()
            self.assertEqual(resumed[DESK]["last"], dict(token=desk["pending"]["token"],
                                                         outcome="refused", recipient="primary"))
            # An enabled but faulted service retains its last view and revision.
            self.assertEqual(resumed[broken["id"]], fault)
            revoked = self.call("revoke", pin=fault["pin"])
            self.call("retire", pin=revoked[broken["id"]]["pin"])
            self.desk_sample(spec, "Refused")
        self.assertEqual((reviewer.read_bytes(), producer.read_bytes()), (b"", b""))

    def test_trial(self):
        before = digest(HGS)
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        name, record, target, log, path, save = self.prepare()
        self.assertEqual(self.call(), {})
        db = self.root / "state/resident-services-v1/services.sqlite3"
        self.assertFalse(db.exists())
        spec = self.shift_spec(target)
        self.call("install", error="digest", **dict(spec, sha256="0" * 64))
        self.call("install", error="target", **dict(spec, target=dict(target, runId=str(uuid.uuid4()))))
        self.assertFalse(db.exists())
        first = self.call("install", **spec)["shift.desk"]
        self.assertEqual(first["status"], "paused")
        self.call("act", pin=first["pin"], id=1)
        self.call("act", pin=first["pin"], id=1, error="stale")
        pulse = os.environ.get("ZERUS_PULSE_WASM")
        if pulse:
            self.call("install", id="example.pulse", module=pulse, sha256=digest(Path(pulse)),
                      target=target, grants={"session.observe/1": True, "session.send.review/1": False})
        with self.supervisor():
            self.until(lambda s, p: s["status"] == "idle" and (not p or p["status"] == "idle"))
            save(dict(record, phase="working", activity="busy"))
            self.until(lambda s, p: s["status"] == "busy" and (not p or p["status"] == "busy"))
            save(record)
            idle = self.until(lambda s, p: s["status"] == "idle" and (not p or p["status"] == "idle"))
            self.call("act", pin=idle["pin"], id=2)
            waiting = self.until(lambda s, p: s["pending"])
            self.assertEqual(waiting["pending"]["text"], "Please review the shift brief.")
            review = dict(id=spec["id"], target=target, sha256=spec["sha256"], **waiting["pending"])
            self.call("approve", pin=waiting["pin"], review=dict(review, text="Changed"), error="review")
            self.call("approve", pin=waiting["pin"], review=review, error="consent")
            with closing(sqlite3.connect(db)) as conn:
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM journal").fetchone()[0], 0)
            capture = os.environ.get("ZERUS_RESIDENT_CAPTURE")
            if capture:
                with open(capture, "x") as f:
                    json.dump(dict(entries=list(self.call().values())), f)
        self.assertEqual(self.call()["shift.desk"]["status"], "paused")
        self.call("approve", pin=waiting["pin"], review=review, error="review")
        with self.supervisor():
            fresh = self.until(lambda s, p: s["pin"] != waiting["pin"] and (
                not p or int(p["page"]["rows"][-1]["value"]) >= 1))
            self.assertEqual(fresh["pending"], waiting["pending"])
            self.call("approve", pin=waiting["pin"], review=review, error="stale")
            save(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, p: s["status"] == "busy")
            self.call("approve", pin=busy["pin"], review=review, error="review")
            self.call("reject", pin=busy["pin"])
            rejected = self.until(lambda s, p: s["last"] and s["tab"]["rows"][0]["value"] == "Busy")
            self.assertEqual(rejected["last"]["outcome"], "refused")
            self.call("act", pin=rejected["pin"], id=3)
            save(record)
            retry = self.until(lambda s, p: s["pending"])
            self.assertNotEqual(retry["pending"]["token"], waiting["pending"]["token"])
            self.assertEqual(retry["page"]["rows"][-1]["value"], "Refused")
            save(dict(record, run_id=str(uuid.uuid4())))
            offline = self.until(lambda s, p: s["status"] == "offline")
            self.call("revoke", pin=offline["pin"])
            self.call("retire", pin=self.call()["shift.desk"]["pin"])
            save(record)
        self.assertNotIn("shift.desk", self.call())
        new = self.call("install", **spec)["shift.desk"]
        self.assertNotEqual(first["pin"]["generation"], new["pin"]["generation"])
        self.call("act", pin=first["pin"], id=1, error="stale")
        # Reconstruct the two durable interruption points in this disposable
        # registry. The original CLI is gone. Recovery has no send authority.
        for accepted in (False, True):
            with self.supervisor():
                pending = self.until(lambda s, p: s["pending"])
            token = pending["pending"]["token"]
            generation = pending["pin"]["generation"]
            review = dict(id=spec["id"], sha256=spec["sha256"], target=target,
                          token=token, text=pending["pending"]["text"])
            with closing(sqlite3.connect(db)) as conn:
                body = json.loads(conn.execute("SELECT body FROM services WHERE generation=?",
                                               (generation,)).fetchone()[0])
                self.assertEqual(body["pending"], pending["pending"])
                body["admitted"] = True
                body["pin"]["revision"] += 1
                conn.execute("UPDATE services SET body=? WHERE generation=?",
                             (encoded(body), generation))
                conn.execute("INSERT INTO journal(token,generation,review,accepted) VALUES(?,?,?,?)",
                             (token, generation, encoded(review), int(accepted)))
                conn.commit()
            with self.supervisor():
                result = self.until(lambda s, p: s["last"] and s["status"] == "idle")
                self.assertEqual(result["last"], {"token": token,
                                                "outcome": "accepted" if accepted else "unknown"})
                self.assertIsNone(result["pending"])
                self.assertFalse(result["admitted"])
                self.assertEqual(log.read_bytes(), b"")
            self.call("revoke", pin=result["pin"])
            self.call("retire", pin=self.call()["shift.desk"]["pin"])
            if not accepted:
                self.call("install", **spec)
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(digest(HGS), before)
        print("Verified host", before, "Shift", spec["sha256"], "Pulse", digest(Path(pulse)) if pulse else "omitted")


if __name__ == "__main__":
    unittest.main()
