"""Private operator CLI with a scripted owner and the real session worker."""

from contextlib import closing, redirect_stderr, redirect_stdout
import fcntl
import io
import json
import os
from pathlib import Path
import secrets
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import control
import configure
import intake
from scripts.extensions.provider_lab import views


def ident():
    return str(uuid.uuid4())


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Control(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.operator = self.root / "operator"
        self.folder = self.root / "project"
        self.folder.mkdir()
        self.config = self.root / "review.json"
        self.config.touch(mode=0o600)
        self.machine = ident()
        self.secrets = [ident(), ident()]
        self.grant, self.ticket = self.secrets
        self.origins = {}
        targets = []
        for number in range(1, 5):
            name = f"codex/fixture/member{number}"
            origin = dict(name=name, machine_id=self.machine, launch_id=ident(), session_id=ident(),
                          conversation_id=ident(), run_id=ident(), fingerprint=secrets.token_hex(32))
            self.origins[name] = origin
            self.secrets.append(origin["fingerprint"])
            slot = dict(agent="codex", folder=str(self.folder), existing=origin)
            targets.append(dict(machine=self.machine, slots=[slot]))
        self.scope = dict(program=str(configure.BASE), cli="/usr/bin/false", project=ident(),
                          targets=targets, limit=64, expires=int(time.time()) + 600)
        self.config.write_text(json.dumps(self.scope))
        self.config_args = ["--config", self.config]
        self.calls, self.messages, self.keys = [], [], []
        self.failure = None
        fake = patch.object(control.session_host.Host, "_run", self.owner)
        fake.start()
        self.addCleanup(fake.stop)

    def owner(self, argv, stdin):
        self.assertEqual(argv[0], self.scope["cli"])
        if argv[-1] == "version":
            self.calls.append("version")
            return b"hgs"
        if argv[1] == "--expect-machine" and argv[3] == "inspect":
            self.calls.append("inspect")
            return control.encode(dict(self.origins[argv[4]], activity="idle"))
        self.assertEqual(argv[1:3], ["extension", "provider"])
        verb = argv[3]
        self.calls.append(verb)
        data = json.loads(stdin) if stdin else {}
        if verb == "authorize":
            self.keys.append(data["key"])
            self.secrets.append(data["key"])
        if self.failure == verb or (self.failure == "send" and verb == "action"):
            raise OSError("Private failure " + self.ticket)
        if verb == "--describe":
            answer = dict(sessionAuthority=dict(api="session.owner/1", existingSession=True))
        elif verb == "authorize":
            self.pins = {s["target"]: s["existing"] for s in data["slots"]}
            self.assertEqual(list(self.pins.values()), list(self.origins.values()))
            answer = dict(owner=self.machine, key=data["key"], grant=self.grant)
        elif verb == "start":
            answer = dict(status="attached", owner=self.machine, request=data["request"],
                          origin=self.pins[data["target"]])
        elif verb == "origin":
            answer = self.origins[argv[4]]
        elif verb == "expect":
            answer = dict(ticket=self.ticket)
        elif verb == "send":
            origin = self.pins[data["target"]]
            self.assertEqual(origin, data["origin"])
            self.messages.append(origin["name"])
            answer = dict(status="submitted", request_id=data["request"], digest=control.digest(data["wire"].encode()),
                          transport="terminal", **{k: origin[k] for k in ("name", "run_id", "conversation_id")})
        elif verb == "receipt":
            answer = dict(status="confirmed", active=True, value=1)
        elif verb in ("revoke", "close"):
            answer = dict(status="revoked")
        else:
            self.fail(verb)
        return control.encode(answer)

    def args(self, action, *options):
        return list(map(str, [action, "--operator", self.operator, *options]))

    def cli(self, action, *options, fail=False):
        stdout, stderr = io.StringIO(), io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            code = control.main(self.args(action, *options))
        line, other = (stderr, stdout) if fail else (stdout, stderr)
        self.assertEqual((code, other.getvalue()), (2 if fail else 0, ""), action)
        self.assertLessEqual(len(line.getvalue()), control.LIMIT + 1)
        for secret in self.secrets:
            self.assertNotIn(secret, line.getvalue())
        return json.loads(line.getvalue())

    def plan(self):
        return self.cli("plan", *self.config_args)["scopeSha256"]

    def install(self, fail=False):
        return self.cli("install", *self.config_args, "--scope", self.plan(), fail=fail)

    def offer(self):
        return self.cli("view")["offer"]

    def click(self, key, value=None):
        opts = ["--value", value] if value else []
        ref = self.offer()
        answer = self.cli("command", "--id", key, "--offer", ref, *opts)
        self.assertEqual(answer, {"status": "applied"})
        return ref

    def open_free(self):
        self.install()
        for action in ("phases", "mode", "home", "approve"):
            self.click(action)

    def test_import_reads_a_bounded_document_without_putting_plan_text_in_arguments(self):
        self.install()
        self.click("designer")
        page = self.cli("view")
        action = next(a for a in page["view"]["actions"] if a["id"] == "import-plan")
        self.assertEqual(action["document"], {"maxBytes": 65536})
        args = ["command", "--id", action["id"], "--offer", page["offer"], "--document-stdin"]
        private = "Private plan content"
        self.secrets.append(private)
        task = dict(text=private, owner=2, minutes=5, criteria="", deps=[], pipeline="docs")
        plan = dict(format="whitewh.team/1", name="Field manual", goal="Review the manual",
                    members=["Lead", "Writer", "Editor", "Reviewer"],
                    phases=[dict(name="Draft", barrier=True, tasks=[task])])
        data = json.dumps(plan).encode().ljust(65536, b"\t")
        for bad in (b"", b"\xff", data + b" "):
            with patch.object(sys, "stdin", io.TextIOWrapper(io.BytesIO(bad))):
                self.assertEqual(self.cli(*args, fail=True), {"error": "invalid_document"})
        self.assertEqual(self.cli(*args, "--value", "x", fail=True), {"error": "invalid_arguments"})
        with patch.object(sys, "stdin", io.TextIOWrapper(io.BytesIO(data))):
            self.assertEqual(self.cli(*args), {"status": "applied"})
        self.assertEqual(self.cli("outcome", "--offer", page["offer"]), {"status": "applied"})
        self.assertFalse(self.messages)

    def test_isolated_script_and_changed_review(self):
        cmd = [sys.executable, "-IB", control.__file__, *self.args("plan", *self.config_args)]
        plan = json.loads(subprocess.check_output(cmd, cwd=self.root, timeout=10))
        self.assertNotIn("fingerprint", str(plan))
        self.assertEqual(control.digest(control.encode(plan["scope"])), plan["scopeSha256"])
        self.assertEqual(plan["scopeSha256"], self.plan())
        self.scope["targets"].reverse()
        self.config.write_text(json.dumps(self.scope))
        self.assertEqual(self.cli("install", *self.config_args, "--scope", plan["scopeSha256"], fail=True),
                         {"error": "different_proposal"})
        self.assertFalse(self.operator.exists())
        self.assertFalse(self.calls)

    def test_change_cli_program_folder_or_origin_invalidates_approval(self):
        executable = self.root / "dummy"
        executable.write_bytes(b"fixture")
        executable.chmod(0o700)
        program = self.root / "generated.py"
        program.write_bytes(configure.render(4))
        program.chmod(0o600)
        self.scope.update(cli=str(executable), program=str(program))
        self.config.write_text(json.dumps(self.scope))
        before = self.plan()
        executable.write_bytes(b"altered")
        self.cli("install", *self.config_args, "--scope", before, fail=True)
        before = self.plan()
        self.folder.rename(self.root / "prior")
        self.folder.mkdir()
        self.cli("install", *self.config_args, "--scope", before, fail=True)
        before = self.plan()
        self.scope["targets"][0]["slots"][0]["existing"]["fingerprint"] = secrets.token_hex(32)
        self.config.write_text(json.dumps(self.scope))
        self.cli("install", *self.config_args, "--scope", before, fail=True)
        before = self.plan()
        program.write_bytes(program.read_bytes() + b"\n")
        self.cli("install", *self.config_args, "--scope", before, fail=True)
        self.assertFalse(self.calls)

    def test_unsafe_inputs_stop_before_owner_contact(self):
        original = self.config.read_bytes()
        for raw in [b"{}", b"x" * (control.LIMIT + 1), b'{"limit":1,' + original[1:],
                    control.encode(dict(self.scope, targets=self.scope["targets"][:3])),
                    control.encode(dict(self.scope, targets=self.scope["targets"][:1] * 4)),
                    control.encode(dict(self.scope, program="relative.py")),
                    control.encode(dict(self.scope, expires=1)), control.encode(dict(self.scope, limit=129)),
                    control.encode(dict(self.scope, unexpected=self.ticket))]:
            self.config.write_bytes(raw)
            self.cli("plan", *self.config_args, fail=True)
        self.config.write_bytes(original)
        self.config.chmod(0o644)
        self.cli("plan", *self.config_args, fail=True)
        self.config.chmod(0o600)
        link = self.root / "alias"
        link.symlink_to(self.config)
        self.cli("plan", "--config", link, fail=True)
        self.cli("plan", *self.config_args, "--unknown", self.ticket, fail=True)
        self.root.chmod(0o755)
        self.cli("plan", *self.config_args, fail=True)
        self.assertFalse(self.operator.exists())
        self.assertFalse(self.calls)

    def test_lost_enrollment_and_revocation_recover_original_grant(self):
        self.failure = "authorize"
        self.install(fail=True)
        self.assertEqual(self.cli("status")["status"], "enrolling")
        self.cli("run", fail=True)
        self.failure = None
        self.assertEqual(self.cli("enroll")["status"], "active")
        self.assertEqual(self.keys, [self.keys[0]] * 2)
        self.cli("enroll", fail=True)
        self.cli("remove", fail=True)
        self.failure = "revoke"
        self.cli("revoke", fail=True)
        self.assertEqual(self.cli("status")["status"], "closing")
        self.cli("remove", fail=True)
        self.cli("run", fail=True)
        self.failure = None
        self.assertEqual(self.cli("revoke")["status"], "revoked")
        self.assertEqual(self.cli("remove")["status"], "removed")
        self.cli("view", fail=True)
        rows = self.cli("audit", "--decisions")["rows"]
        self.assertEqual([r["action"] for r in rows], ["install", "revoke", "remove"])
        self.assertFalse(self.messages)

    def test_upgraded_cli_approval_is_only_for_revoke(self):
        executable = self.root / "dummy"
        executable.write_bytes(b"fixture")
        executable.chmod(0o700)
        self.scope["cli"] = str(executable)
        self.config.write_text(json.dumps(self.scope))
        self.install()
        executable.write_bytes(b"new")
        sha = control.digest(b"new")
        self.assertEqual(self.cli("run", fail=True), {"error": "changed_cli"})
        self.assertEqual(self.cli("watch", "--seconds", 10, fail=True), {"error": "changed_cli"})
        self.cli("run", "--new-cli-sha256", sha, fail=True)
        self.cli("enroll", "--new-cli-sha256", sha, fail=True)
        self.cli("revoke", fail=True)
        self.cli("revoke", "--new-cli-sha256", "0" * 64, fail=True)
        self.assertEqual(self.cli("status")["status"], "active")
        self.assertNotIn("revoke", self.calls)
        self.assertEqual(self.cli("revoke", "--new-cli-sha256", sha)["status"], "revoked")
        self.assertEqual(self.cli("run", fail=True), {"error": "changed_cli"})
        self.assertEqual(self.cli("remove")["status"], "removed")
        self.assertEqual(self.calls.count("revoke"), 1)

    def test_unrelated_store_never_opens_for_migration(self):
        self.operator.mkdir(mode=0o700)
        path = self.operator / "operator.db"
        path.touch(mode=0o600)
        with closing(sqlite3.connect(path)) as db:
            db.executescript("CREATE TABLE owners(machine TEXT); CREATE TABLE effects(seq INTEGER)")
        before = path.read_bytes()
        for action in ("view", "run", "status", "revoke", "remove"):
            self.assertEqual(self.cli(action, fail=True), {"error": "unrecognized_operator"})
        self.assertEqual(before, path.read_bytes())
        self.assertFalse(self.calls)

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_removal_preserves_interrupted_input_after_revocation(self):
        self.install()
        offer = self.offer()
        with patch.object(views.Views, "_finish", side_effect=OSError(self.ticket)):
            self.cli("command", "--offer", offer, "--id", "add", "--value", "One", fail=True)
        self.cli("remove", "--acknowledge-unresolved", fail=True)
        self.assertTrue(self.cli("revoke")["unresolved"])
        self.cli("outcome", "--offer", offer, fail=True)
        self.assertEqual(self.cli("remove", fail=True), {"error": "unresolved_input"})
        result = self.cli("remove", "--acknowledge-unresolved")
        self.assertEqual((result["status"], result["unresolved"]), ("removed", True))
        rows = self.cli("audit", "--decisions")["rows"]
        self.assertEqual([r["outcome"] for r in rows if r["action"] == "command"], ["unknown"])
        self.assertFalse(self.messages)

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_open_display_during_worker_cycle_and_refuse_before_command_admission(self):
        self.install()
        lock = os.open(self.operator, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, lock)
        fcntl.flock(lock, fcntl.LOCK_EX)
        with patch.object(control.session_host, "time", wraps=time) as clock:
            clock.sleep.side_effect = lambda _: fcntl.flock(lock, fcntl.LOCK_UN)
            offer = self.offer()
            clock.sleep.assert_called_once()

        args = ["--offer", offer, "--id", "add", "--value", "Only once"]
        fcntl.flock(lock, fcntl.LOCK_EX)
        with patch.object(control.SourceViews, "access_timeout", .01):
            self.assertEqual(self.cli("command", *args, fail=True), {"error": "display_busy"})
        fcntl.flock(lock, fcntl.LOCK_UN)
        self.assertEqual(self.cli("outcome", "--offer", offer)["status"], "stale")
        self.assertFalse(any(row["action"] == "command" for row in self.cli("audit", "--decisions")["rows"]))
        new = self.click("add", "Only once")
        self.assertEqual(self.cli("outcome", "--offer", new)["status"], "applied")
        self.assertEqual(self.cli("audit")["rows"], [])

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_ui_offer_interruption_and_recovery(self):
        self.install()
        first, offer = self.offer(), self.offer()
        self.assertEqual(self.cli("outcome", "--offer", first)["status"], "stale")
        args = ["--offer", offer, "--id", "add", "--value", "Only once"]
        with patch.object(views.Views, "_finish", side_effect=OSError(self.ticket)):
            self.cli("command", *args, fail=True)
        self.assertEqual(self.cli("view")["unresolved"], offer)
        with closing(sqlite3.connect(self.operator / "operator.db")) as db:
            token = db.execute("SELECT token FROM view_tickets WHERE status='unknown'").fetchone()[0]
            self.secrets.append(token)
            self.assertEqual(offer, control.reference(token))
        self.cli("run", fail=True)
        self.assertEqual(self.cli("watch", "--seconds", 30, fail=True), {"error": "unresolved_input"})
        self.assertEqual(self.cli("outcome", "--offer", offer), {"status": "applied"})
        self.assertEqual(self.cli("command", *args)["status"], "stale")
        self.assertEqual(self.cli("outcome", "--offer", offer), {"status": "applied"})
        self.assertEqual(self.cli("run")["total"], 1)
        self.assertNotIn("start", self.calls)
        self.assertEqual(len([r for r in self.cli("audit", "--decisions")["rows"]
                              if r["outcome"] == "applied"]), 1)

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_real_provider_draft_pause_approval_run_review_and_audit(self):
        self.install()
        self.click("add", "Check the change")
        self.assertEqual(self.cli("run")["status"], "draft")
        self.assertEqual(self.cli("watch", "--seconds", 10)["stop"], "draft")
        self.click("approve")
        self.assertEqual(self.cli("quiesce", "--offer", self.offer()), {"status": "applied"})
        self.assertEqual(self.cli("run")["status"], "paused")
        self.assertEqual(self.cli("watch", "--seconds", 10)["stop"], "paused")
        self.assertNotIn("start", self.calls)
        self.click("resume")
        for steps in (0, 129):
            self.cli("run", "--steps", steps, fail=True)
        with patch.object(time, "sleep", return_value=None):
            result = self.cli("run", "--steps", 14)
        self.assertEqual((result["status"], result["completed"]), ("done", 1))
        self.assertEqual(self.messages, ["codex/fixture/member2", "codex/fixture/member4"])
        page = self.cli("audit", "--limit", 2)
        remaining = self.cli("audit", "--after", page["after"])
        self.assertEqual([row["seq"] for row in page["rows"] + remaining["rows"]], [1, 2, 3, 4])
        self.cli("audit", "--limit", 101, fail=True)
        self.cli("revoke")
        self.cli("run", fail=True)
        self.cli("remove")
        self.assertEqual(self.cli("audit")["after"], 4)
        self.assertEqual(self.calls.count("send"), 2)

    def test_watch_needs_lifetime_and_original_generation(self):
        self.install()
        for args in ([], ["--seconds", 0], ["--seconds", 86401], ["--seconds", "none"]):
            self.cli("watch", *args, fail=True)
        self.assertEqual(self.cli("watch", "--seconds", 30, "--generation", ident(), fail=True),
                         {"error": "wrong_generation"})
        now = [time.monotonic()]
        verify = control.executable

        def delayed_check(value):
            now[0] += 2
            return verify(value)

        with patch.object(time, "monotonic", side_effect=lambda: now[0]), patch.object(
                control, "executable", side_effect=delayed_check):
            report = self.cli("watch", "--seconds", 1)
            self.assertEqual((report["stop"], report["steps"]), ("deadline", 0))
        self.assertEqual(self.calls, ["version", "--describe", "authorize"])

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_watch_wakes_park_without_a_journal_edit(self):
        self.install()
        self.click("add", "Continue after the delay")
        self.click("approve")
        self.click("open", "1")
        self.click("park", "after 2")
        value = self.cli("run")
        self.assertEqual(value["parked"], [1])
        self.assertNotIn("start", self.calls)
        calls = []

        def wait(wake, seconds):
            calls.append(seconds)
            self.assertLess(len(calls), 40)
            if time.time() < value["wake"]:
                self.assertNotIn("start", self.calls)
                time.sleep(seconds)

        generation = self.cli("status")["generation"]
        with patch.object(control, "wait_cycle", side_effect=wait):
            result = self.cli("watch", "--seconds", 30, "--generation", generation, "--until-done")
        self.assertEqual((result["stop"], result["completed"]), ("done", 1))

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_watch_idle_then_urgent_input_and_clean_completion(self):
        self.open_free()
        generation = self.cli("status")["generation"]
        waits = []

        def inject(wake, seconds):
            waits.append(seconds)
            self.assertLess(len(waits), 18)
            if len(waits) == 3:
                # Arrives after two idle polls. A repeated incident still
                # consumes just one task and one set of owner operations.
                self.assertEqual(waits, [2, 2, 2])
                with closing(control.session_host.Host(self.operator, cli="/usr/bin/false")) as host:
                    plan = intake.plan(host, "Check alarm", 1, int(time.time()) + 90)
                    monitor = intake.Watch(host, plan)
                    req = dict(key=monitor.key, request=secrets.token_hex(16))
                    self.secrets.append(monitor.key)
                    for _ in range(2):
                        self.assertEqual(monitor.submit(req), {"status": "applied"})
            if self.calls.count("receipt") == 2:
                self.click("phases")
                self.click("close")

        with patch.object(control, "wait_cycle", side_effect=inject):
            result = self.cli("watch", "--seconds", 120, "--generation", generation, "--until-done")
        self.assertEqual((result["status"], result["stop"], result["generation"]), ("done", "done", generation))
        self.assertEqual((result["completed"], result["total"], result["effects"]), (1, 1, 4))
        self.assertEqual(result["steps"], len(waits) - 1)
        self.assertEqual(self.messages, ["codex/fixture/member2", "codex/fixture/member4"])
        self.assertEqual(self.calls.count("authorize"), 1)

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_watch_uncertain_input_backs_off_until_revoked(self):
        self.install()
        self.click("add", "One attempt")
        self.click("approve")
        self.failure = "send"
        waits = []

        def revoke(wake, seconds):
            waits.append(seconds)
            if len(waits) == 9:
                self.assertEqual(self.cli("revoke")["status"], "revoked")

        with patch.object(control, "wait_cycle", side_effect=revoke):
            result = self.cli("watch", "--seconds", 120)
        self.assertEqual(result["stop"], "inactive")
        self.assertEqual(waits[-4:], [8] * 4)
        self.assertEqual(self.calls.count("send"), 1)
        self.assertGreater(self.calls.count("action"), 1)
        self.assertEqual(self.cli("audit")["rows"][-1]["state"], "unknown")

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_watch_time_limit_expiry_and_cli_replaced_while_idle(self):
        binary = self.root / "dummy"
        binary.write_bytes(b"fixture")
        binary.chmod(0o700)
        self.scope["cli"] = str(binary)
        self.config.write_text(json.dumps(self.scope))
        self.open_free()
        result = self.cli("watch", "--seconds", 1)
        self.assertEqual((result["stop"], result["steps"]), ("deadline", 1))
        with patch.object(control, "wait_cycle", side_effect=lambda *_: binary.write_bytes(b"changed")):
            self.assertEqual(self.cli("watch", "--seconds", 30, fail=True), {"error": "changed_cli"})
        binary.write_bytes(b"fixture")
        wall = [time.time()]
        with patch.object(time, "time", side_effect=lambda: wall[0]), patch.object(
                control, "wait_cycle", side_effect=lambda *_: wall.__setitem__(0, self.scope["expires"] + 1)):
            self.assertEqual(self.cli("watch", "--seconds", 30)["stop"], "inactive")
        self.assertEqual(self.cli("status")["status"], "expired")
        self.assertEqual(self.calls, ["version", "--describe", "authorize"])

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_watch_real_signals_and_exclusive_scheduler(self):
        self.open_free()
        # Only the test's own child receives a signal. It has an idle Free
        # phase, an inert CLI and no session credentials.
        child = """import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import control
wait = control.wait_cycle
def ready(wake, seconds):
    Path(sys.argv[2]).touch()
    wait(wake, seconds)
control.wait_cycle = ready
raise SystemExit(control.main(sys.argv[3:]))
"""
        for number in (signal.SIGINT, signal.SIGTERM):
            ready = self.root / str(number)
            args = [sys.executable, "-IB", "-c", child, Path(control.__file__).parent, ready,
                    *self.args("watch", "--seconds", 60)]
            with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  start_new_session=True) as process:
                try:
                    end = time.monotonic() + 10
                    while not ready.exists() and process.poll() is None and time.monotonic() < end:
                        time.sleep(.02)
                    self.assertTrue(ready.exists())
                    self.assertEqual(self.cli("watch", "--seconds", 1, fail=True), {"error": "coordinator_busy"})
                    self.assertEqual(self.cli("run", fail=True), {"error": "coordinator_busy"})
                    self.assertEqual(self.cli("status")["status"], "active")
                    process.send_signal(number)
                    out, err = process.communicate(timeout=5)
                finally:
                    if process.poll() is None:
                        process.kill()
                        process.wait(timeout=5)
                self.assertEqual((process.returncode, err), (0, b""))
                report = json.loads(out)
                self.assertEqual((report["stop"], report["status"], report["steps"]), ("signal", "open", 1))
        self.assertEqual(self.cli("run")["status"], "open")

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_release_ticket_only_in_exclusive_private_file(self):
        self.install()
        path = self.root / "build"
        self.cli("view", "--build-file", path, fail=True)
        self.assertFalse(path.exists())
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("home")
        self.click("add", "Verify package")
        self.click("open", "1")
        self.click("pipeline", "publish")
        self.click("home")
        self.click("approve")
        with patch.object(control, "wait_cycle"):
            report = self.cli("watch", "--seconds", 30)
        self.assertEqual(report["stop"], "gate")
        self.assertEqual(report["status"], "build")
        self.assertNotIn("ticket", report)
        self.click("workflow")
        self.click("waiting")
        self.cli("view", "--build-file", self.folder / "ticket", fail=True)
        self.assertFalse((self.folder / "ticket").exists())
        frame = self.cli("view", "--build-file", path)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        ticket = path.read_text().strip()
        self.assertRegex(ticket, r"^[0-9a-f]{32}$")
        self.secrets.append(ticket)
        self.assertNotIn(ticket, str(frame))
        self.assertIn("[private]", str(frame))
        self.cli("view", "--build-file", path, fail=True)
        self.assertEqual(self.cli("run")["status"], "build")
        # A scripted build result advances the fixture. The control command
        # itself has no notification or Git authority.
        with closing(control.session_host.Host(self.operator, cli="/usr/bin/false")) as host:
            answer = host.notify(secrets.token_hex(16), f"{ticket} pass {'c' * 64}")
            self.assertEqual(answer, {"status": "applied"})
        with patch.object(control, "wait_cycle"):
            report = self.cli("watch", "--seconds", 30)
        self.assertEqual(report["stop"], "gate")
        self.assertEqual((report["status"], report["gate"]), ("waiting", "land"))
        self.assertNotIn("ticket", report)
        recovered = self.root / "build-again"
        self.cli("view", "--build-file", recovered)
        self.assertEqual(recovered.read_bytes(), path.read_bytes())


if __name__ == "__main__":
    unittest.main()
