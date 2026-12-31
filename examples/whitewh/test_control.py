"""Private operator CLI with a scripted owner and the real session worker."""

from contextlib import closing, redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import secrets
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
        if self.failure == verb:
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
        self.click("approve")
        self.assertEqual(self.cli("quiesce", "--offer", self.offer()), {"status": "applied"})
        self.assertEqual(self.cli("run")["status"], "paused")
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
        with patch.object(time, "sleep", return_value=None):
            report = self.cli("run", "--steps", 14)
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
        with patch.object(time, "sleep", return_value=None):
            report = self.cli("run", "--steps", 14)
        self.assertEqual((report["status"], report["gate"]), ("waiting", "land"))
        self.assertNotIn("ticket", report)
        recovered = self.root / "build-again"
        self.cli("view", "--build-file", recovered)
        self.assertEqual(recovered.read_bytes(), path.read_bytes())


if __name__ == "__main__":
    unittest.main()
