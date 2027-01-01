"""Private release evidence. No owner CLI, production refs or live sessions."""

from contextlib import contextmanager, closing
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

import source_archive as check
from provider_build import fixture
import whitewh
from test_whitewh import Operator, SOURCE_PAGE as PAGE


class LostReply(Exception):
    pass


@contextmanager
def concurrent_pump(host, reserved, *, writes=(1,)):
    """A separate process owns the real operator lock after admission and at notify."""
    hold = """import fcntl, os, sys, time
fd = os.open(sys.argv[1], os.O_RDONLY | os.O_DIRECTORY)
fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
print('ready', flush=True)
time.sleep(1.25)
"""
    acquire, delayed = host._lock, set()
    count = 0

    @contextmanager
    def contended(*args, **kwargs):
        nonlocal count
        admitted = host._has(reserved) and host.db.execute(f"SELECT 1 FROM {reserved} LIMIT 1").fetchone()
        if admitted and (args or kwargs):
            count += 1
            stage = count
        else:
            stage = "notify"
        if admitted and stage not in delayed and (stage == "notify" or stage in writes):
            delayed.add(stage)
            with subprocess.Popen([sys.executable, "-ISB", "-c", hold, str(host.root)],
                                  stdout=subprocess.PIPE) as pump:
                if pump.stdout.readline() != b"ready\n":
                    raise AssertionError("parallel pump could not take the lease")
                with acquire(*args, **kwargs):
                    yield
        else:
            with acquire(*args, **kwargs):
                yield

    with patch.object(host, "_lock", contended):
        yield delayed


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class SourceArchive(unittest.TestCase):
    pipeline = "release"

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve() / "operator"
        self.job = fixture()
        self.repo = self.job.__enter__().checkout
        self.addCleanup(self.job.__exit__, None, None, None)
        self.head = check.git(self.repo, "rev-parse", "HEAD").decode().strip()
        self.project = str(uuid.uuid4())
        machine = str(uuid.uuid4())
        targets = [dict(machine=machine, slots=[dict(agent="codex", folder="/fixture")]) for _ in range(4)]
        approval = dict(package="whitewh.teams", project=self.project, targets=targets,
                        sha256=check._sha(check.PROGRAM.read_bytes()), expires=int(time.time()) + 600, limit=128)
        self.host = check.ToolHost.prepare(self.root, check.PROGRAM, approval, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        # Activate only this test's synthetic database. No enrollment or grants.
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")
        self.host.state_dir.mkdir(mode=0o700)
        self.path = self.host.state_dir / "checkpoint"
        self.owner = Operator()
        setup = (("designer", None), ("catalog", None), ("publication", "publish"),
                 ("home", None)) if self.pipeline == "publish" else ()
        if self.pipeline == "preflight":
            setup = (("designer", None), ("catalog", None), ("builder", None),
                     ("append-gate", "command"), ("save", "preflight"), ("home", None))
        for key, value in (*setup, ("add", "Verify source archive"), ("open", "1"),
                           ("pipeline", self.pipeline), ("home", None), ("approve", None)):
            action = dict(PAGE, id=key, revision=whitewh.view(self.path, PAGE)["revision"], request=uuid.uuid4().hex)
            if value is not None:
                action.update(value=value)
            self.assertEqual(whitewh.command(self.path, action), {"status": "applied"})
        self.ticket = self.advance("waiting" if self.pipeline == "preflight" else "build")["ticket"]
        self.invocations = []

    def advance(self, status):
        for _ in range(12):
            self.owner.reset()
            report = whitewh.native_step(self.path, self.owner)
            if report["status"] == status:
                return report
        self.fail(f"Expected {status} in {report}")

    @contextmanager
    def worker(self):
        # The real host admission, input journal and provider callbacks. The
        # separate CLI test below also runs the actual isolated process.
        yield self

    def invoke(self, host, method, event):
        self.assertIn(method, ("notify", "outcome"))
        self.invocations.append(method)
        return getattr(whitewh, method)(self.path, event)

    def plan(self):
        return check.proposal(self.host, self.repo, self.head, self.ticket)[0]

    def build(self, expected=None):
        expected = expected or self.plan()["scopeSha256"]
        with patch.object(self.host, "_worker", self.worker):
            return check.run(self.host, self.repo, self.head, self.ticket, expected)

    def status(self):
        return check.status(self.root, self.ticket)

    def recover(self):
        with patch.object(self.host, "_worker", self.worker):
            return check.recover(self.host, self.ticket)

    def test_runner_and_archive_cannot_reserve_the_same_ticket(self):
        approval = self.plan()["scopeSha256"]
        with self.host.db:
            self.host.db.execute("CREATE TABLE whitewh_runs(ticket TEXT PRIMARY KEY)")
            self.host.db.execute("INSERT INTO whitewh_runs VALUES(?)", (self.ticket,))
        with self.assertRaisesRegex(check.ReviewError, "already_reserved"):
            self.build(approval)
        self.assertEqual(self.status(), {"status": "missing"})

    def test_artifact_and_gate_bound_to_approved_scope(self):
        source_before = check.git(self.repo, "for-each-ref")
        (self.repo / "untracked").write_text("private working file")
        (self.repo / "sum.c").write_text("draft, outside the selected commit")
        proposal = self.plan()
        self.assertEqual(self.status(), {"status": "missing"})
        with patch.object(check, "archive", wraps=check.archive) as operation:
            evidence = self.build(proposal["scopeSha256"])
            self.assertEqual(self.status(), evidence)
            self.assertEqual(self.recover(), evidence)
            with self.assertRaisesRegex(check.ReviewError, "stale_gate"):
                self.build(proposal["scopeSha256"])
            self.assertEqual(operation.call_count, 1)
            self.assertFalse(operation.call_args[0][1].exists())
        self.assertEqual(evidence["status"], "applied")
        self.assertEqual(self.invocations, ["notify"])
        self.assertEqual(self.advance("done")["completed"], 1)
        self.assertEqual(evidence["scope"], proposal["scope"])
        scope = evidence["scope"]
        self.assertEqual((scope["task"], scope["attempt"], scope["ticket"]), (1, 1, self.ticket))
        self.assertEqual((scope["generation"], scope["project"]), (self.host.generation, self.project))
        self.assertEqual(scope["source"]["head"], self.head)
        self.assertEqual(scope["source"]["tree"], check.git(self.repo, "rev-parse", "HEAD^{tree}").decode().strip())
        self.assertEqual(scope["source"]["files"], 1)
        self.assertRegex(evidence["receipt"]["artifactSha256"], "^[0-9a-f]{64}$")
        with closing(sqlite3.connect(self.path)) as db:
            value = db.execute("SELECT state,evidence FROM stage_run WHERE id='build-1-1'").fetchone()
            self.assertEqual(value, ("passed", check._sha(check.canonical(evidence["receipt"]))))
        self.assertEqual(check.git(self.repo, "for-each-ref"), source_before)
        self.assertEqual((self.repo / "sum.c").read_text(), "draft, outside the selected commit")
        self.host.close()
        self.assertEqual(self.status(), evidence)

    def test_wrong_scope_head_ticket_and_program_refused(self):
        with self.assertRaisesRegex(check.ReviewError, "different_proposal"):
            self.build("0" * 64)
        with self.assertRaisesRegex(check.ReviewError, "changed_head"):
            check.proposal(self.host, self.repo, "1" * 40, self.ticket)
        with self.assertRaisesRegex(check.ReviewError, "stale_gate"):
            check.proposal(self.host, self.repo, self.head, secrets.token_hex(16))
        with self.host.db:
            self.host.db.execute("UPDATE installation SET program=?", (b"other code",))
        with self.assertRaisesRegex(check.ReviewError, "unreviewed_program"):
            self.plan()
        self.assertEqual(self.status(), {"status": "missing"})

    def test_new_generation_cannot_consume_old_approval(self):
        original = self.plan()
        with self.host.db:
            self.host.db.execute("UPDATE installation SET generation=?", (str(uuid.uuid4()),))
        with closing(check.session_host.Host(self.root, cli="/usr/bin/false")) as other:
            with self.assertRaisesRegex(check.ReviewError, "different_proposal"):
                check.run(other, self.repo, self.head, self.ticket, original["scopeSha256"])
        self.assertEqual(self.status(), {"status": "missing"})

    def test_replaced_artifact_leaves_only_unconfirmed_reservation(self):
        verifier = check.verify

        def replace(entries, folder, artifact, pin, digest):
            verifier(entries, folder, artifact, pin, digest)
            raw = artifact.read_bytes()
            artifact.unlink()
            artifact.write_bytes(raw)

        with patch.object(check, "verify", replace), self.assertRaisesRegex(check.ReviewError, "changed_artifact"):
            self.build()
        self.assertEqual(self.status()["status"], "unconfirmed")
        self.assertEqual(self.recover(), self.status())
        self.assertFalse(self.invocations)
        with self.assertRaisesRegex(check.ReviewError, "already_reserved"):
            self.build()

    def test_changed_checkout_bytes_never_reach_the_gate(self):
        original = check.checkout

        def edit(repo, entries, destination):
            original(repo, entries, destination)
            (destination / "sum.c").write_bytes(b"substitution")

        with patch.object(check, "checkout", edit), self.assertRaisesRegex(check.ReviewError, "changed_blob"):
            self.build()
        self.assertFalse(self.invocations)
        self.assertEqual(self.status()["status"], "unconfirmed")

    def test_unsupported_link_refused_before_reservation(self):
        (self.repo / "link").symlink_to("sum.c")
        check.git(self.repo, "add", "link")
        check.git(self.repo, "commit", "-m", "Fixture with link")
        self.head = check.git(self.repo, "rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(check.ReviewError, "unsupported_entry"):
            self.plan()
        self.assertEqual(self.status(), {"status": "missing"})

    def test_changed_head_while_packaging(self):
        verifier = check.verify

        def change(*args):
            verifier(*args)
            # Only the disposable fixture's detached HEAD.
            check.git(self.repo, "update-ref", "--no-deref", "HEAD", "refs/heads/base")

        with patch.object(check, "verify", change), self.assertRaisesRegex(check.ReviewError, "changed_head"):
            self.build()
        self.assertFalse(self.invocations)
        self.assertEqual(self.status()["status"], "unconfirmed")
        for key in ("workflow", "waiting", "hold-build"):
            action = dict(PAGE, id=key, revision=whitewh.view(self.path, PAGE)["revision"], request=uuid.uuid4().hex)
            if key == "hold-build":
                action["value"] = "hold"
            self.assertEqual(whitewh.command(self.path, action), {"status": "applied"})
        self.assertEqual(self.advance("blocked")["held"], [1])
        late = dict(request=uuid.uuid4().hex, value=f"{self.ticket} pass " + "a" * 64)
        self.assertEqual(whitewh.notify(self.path, late), {"status": "stale"})
        self.assertEqual(self.advance("blocked")["completed"], 0)

    def test_revocation_during_build_fences_notification(self):
        verifier = check.verify

        def revoke(*args):
            verifier(*args)
            self.host.revoke()

        with patch.object(check, "verify", revoke), self.assertRaisesRegex(check.ReviewError, "inactive_operator"):
            self.build()
        self.assertFalse(self.invocations)
        self.assertEqual(self.status()["status"], "unconfirmed")

    def test_lost_reply_uses_only_original_outcome(self):
        invoke = self.invoke

        def lost(*args):
            invoke(*args)
            raise LostReply

        with patch.object(self, "invoke", lost), self.assertRaises(LostReply):
            self.build()
        self.assertEqual(self.status()["status"], "unknown")
        self.assertEqual(self.recover()["status"], "applied")
        self.assertEqual(self.status(), self.recover())
        self.assertEqual(self.invocations, ["notify", "outcome"])
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM notifications").fetchone()[0], 1)

    def test_no_resend_on_lost_operator_admission(self):
        with patch.object(self.host, "notify", side_effect=LostReply), self.assertRaises(LostReply):
            self.build()
        self.assertEqual(self.status()["status"], "unconfirmed")
        self.assertEqual(self.recover(), self.status())
        self.assertFalse(self.invocations)
        with self.assertRaisesRegex(check.ReviewError, "already_reserved"):
            self.build()

    def test_evidence_tampering_is_detected_on_reread(self):
        result = self.build()
        changed = dict(result["receipt"], artifactSha256="0" * 64)
        with self.host.db:
            self.host.db.execute("UPDATE whitewh_archives SET receipt=?", (check.canonical(changed),))
        with self.assertRaisesRegex(check.ReviewError, "changed_receipt"):
            self.status()
        with self.assertRaisesRegex(check.ReviewError, "changed_receipt"):
            self.recover()
        self.assertEqual(self.invocations, ["notify"])

    @unittest.skipUnless(os.environ.get("ZERUS_TEST_BWRAP") == "1", "opt in to isolated Bubblewrap delivery")
    def test_command_line_with_real_isolated_notification(self):
        def command(verb, *args):
            output = subprocess.run([sys.executable, "-IB", check.__file__, verb, "--operator", str(self.root),
                                     "--ticket", self.ticket, *args], capture_output=True, timeout=30)
            self.assertEqual(output.returncode, 0, output.stderr)
            return json.loads(output.stdout)

        selection = ["--repo", str(self.repo), "--head", self.head]
        planned = command("plan", *selection)
        finished = command("run", *selection, "--scope", planned["scopeSha256"])
        self.assertEqual(finished["status"], "applied")
        self.assertEqual(command("status"), finished)
        self.assertEqual(command("recover"), finished)
        self.assertEqual(self.advance("done")["completed"], 1)
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM effects").fetchone()[0], 0)


if __name__ == "__main__":
    unittest.main()
