"""Existing-session admission against the bundled Teams roster in a private home.

Use the normal bundled-workflows build on Linux.
HGS_TEST_BIN=/absolute/path/to/hgs ZERUS_TEST_BWRAP=1 python3 -B tests/test_provider_roster.py -v
"""

from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import threading
import time
import unittest
import uuid

import test_provider_session_host as terminals


ROSTER = terminals.test_pause.REPO / "src/teams/ops/tests/fixtures/cutover-c5/open.sql"


def uid():
    return str(uuid.uuid4())


@unittest.skipUnless(sys.platform == "linux" and terminals.test_pause.TMUX
                     and os.environ.get("ZERUS_TEST_BWRAP") == "1", "opt-in private Linux tmux")
class ProviderRoster(unittest.TestCase):
    def setUp(self):
        # Reuse the isolated HOME, terminal and process custody without inheriting
        # SessionHost's tests. Drive owner admission directly to observe busy.
        self.sessions = terminals.SessionHost()
        self.addCleanup(self.sessions.doCleanups)
        self.sessions.setUp()
        self.owner = self.sessions.fixture
        self.cli = self.owner.cli
        self.machine = self.sessions.machine
        self.origin = self.sessions.existing("codex")
        self.target = uuid.uuid4().hex
        self.approval = dict(owner=self.machine, package="test.roster",
                             project=uid(), generation=uid(), key=uid(), sha256="a" * 64,
                             expires=int(time.time()) + 600, limit=8,
                             slots=[dict(target=self.target, slot=0, agent="codex", account="native-codex",
                                         folder=str(self.owner.project), existing=self.origin)])
        self.path = self.owner.root / "state/teams/teams-v1.sqlite3"
        self.path.parent.mkdir(mode=0o700, exist_ok=True)
        self.path.touch(mode=0o600, exist_ok=False)
        self.db = sqlite3.connect(self.path, check_same_thread=False)
        self.addCleanup(self.db.close)
        self.db.executescript(ROSTER.read_text())
        self.db.execute("PRAGMA journal_mode=WAL")
        self.team, = self.db.execute("SELECT id FROM teams").fetchone()
        self.assertFalse((self.path.parent / "preview").exists())

    def bind(self, field):
        # Isolate each lookup. For the handle-only case the member key is
        # different, so a query that checks only launch/run IDs must fail.
        ident = self.origin[field] if field != "session_id" else uid()
        key = ("launch_id" if field == "session_id" else field) + ":" + ident
        with self.db:
            self.db.execute("DELETE FROM member_handles")
            self.db.execute("""UPDATE members SET machine=?,session_id=?,
                               data=json_set(data,'$.session.machine',?,'$.session.session_id',?)
                               WHERE team=? AND id='m1'""",
                            (self.machine, key, self.machine, key, self.team))
            if field == "session_id":
                self.handle("m1")

    def handle(self, member):
        self.db.execute("INSERT INTO member_handles VALUES(?, ?, ?, ?, ?, ?, 1)",
                        (self.team, member, self.machine, self.origin["session_id"],
                         self.origin["launch_id"], self.origin["name"]))

    def remove_member(self):
        with self.db:
            self.db.execute("""UPDATE members SET state='"removed"',data=json_set(data,'$.state','removed')
                               WHERE team=? AND id='m1'""", (self.team,))

    def status(self, value):
        with self.db:
            self.db.execute("UPDATE teams SET status=?,person_paused=? WHERE id=?",
                            (json.dumps(value), value == "paused", self.team))

    def authorize(self):
        approval = self.cli("authorize", self.approval)
        self.assertEqual(approval["owner"], self.machine)
        self.grant = {k: approval[k] for k in ("key", "grant")}

    def request(self):
        return dict(self.grant, request=uid(), input_sha256="b" * 64, target=self.target, slot=0)

    @staticmethod
    def lookup(action):
        return {key: action[key] for key in ("grant", "key", "request", "input_sha256")}

    def attached(self, action):
        expected = dict(status="attached", owner=self.machine, request=action["request"], origin=self.origin)
        self.assertEqual(self.cli("start", action), expected)
        self.assertEqual(self.cli("action", self.lookup(action)), expected)
        self.assertEqual(len((self.owner.root / "argv.jsonl").read_text().splitlines()), 1)

    def send(self):
        request = self.request()
        registration = self.cli("expect", dict(self.lookup(request), origin=self.origin))
        wire = dict(request_id=request["request"], expected_run_id=self.origin["run_id"],
                    expected_conversation_id=self.origin["conversation_id"], only_when_idle=True,
                    text="Add 19 and 23\n\nZerus result ticket " + registration["ticket"])
        return dict(request, origin=self.origin, wire=json.dumps(wire))

    def submitted(self, action):
        receipt = self.cli("send", action)
        self.assertEqual(receipt, dict(status="submitted", transport="terminal",
                                      name=self.origin["name"], request_id=action["request"],
                                      run_id=self.origin["run_id"], conversation_id=self.origin["conversation_id"],
                                      digest=sha256(action["wire"].encode()).hexdigest()))
        self.assertEqual(self.cli("action", self.lookup(action)), receipt)
        self.assertEqual(self.cli("send", action), receipt)
        self.sessions.wait_for_result("codex")
        self.assertEqual(self.cli("receipt", self.lookup(action)),
                         dict(active=True, status="confirmed", value=42))

    def test_submitted_launch_is_owned_even_before_member_binding(self):
        path = self.path.with_name("member-launch-v1.sqlite3")
        path.touch(mode=0o600)
        db = sqlite3.connect(path)
        self.addCleanup(db.close)
        schema = terminals.test_pause.REPO / "src/desktop/teams"
        for name in ("schema.sql", "bounds.sql"):
            db.executescript((schema / name).read_text())

        def stage(status, launch):
            data = dict(state=status, original=uid(), plan=dict(launch_id=launch))
            with db:
                db.execute("INSERT OR REPLACE INTO originals VALUES(?,?,0,?)",
                           (self.team, "m1", json.dumps(data)))

        for indexed in (False, True):
            if indexed:
                db.execute("CREATE INDEX launch_by_plan ON originals(json_extract(data,'$.plan.launch_id'))")
            for status in ("launch_intent", "launch_unknown", "submitted"):
                with self.subTest(state=status, indexed=indexed):
                    stage(status, self.origin["launch_id"])
                    self.cli("authorize", self.approval, error="occupied")
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 2)
            self.assertEqual(db.execute("SELECT COUNT(*) FROM sqlite_schema WHERE name='launch_by_plan'").fetchone()[0],
                             int(indexed))
        stage("submitted", uid())
        self.authorize()
        stage("submitted", self.origin["launch_id"])
        self.assertEqual(self.cli("start", self.request()), {"status": "refused"})
        self.remove_member()
        self.attached(self.request())
        self.assertFalse((self.owner.root / "answers-codex").exists())

    def test_many_unrelated_pending_launches_do_not_block_legacy_attachment(self):
        path = self.path.with_name("member-launch-v1.sqlite3")
        path.touch(mode=0o600)
        db = sqlite3.connect(path)
        self.addCleanup(db.close)
        schema = terminals.test_pause.REPO / "src/desktop/teams"
        for name in ("schema.sql", "bounds.sql"):
            db.executescript((schema / name).read_text())
        with db:
            for n in range(65):
                db.execute("INSERT INTO originals VALUES(?,?,0,?)",
                           (self.team, str(n), json.dumps(dict(state="submitted", plan=dict(launch_id=uid())))))
        self.authorize()
        db.execute("PRAGMA user_version=1")
        db.execute("DROP INDEX launch_settled")
        self.attached(self.request())

    def test_descriptor_exhaustion_refuses_before_charging_send(self):
        self.authorize()
        self.attached(self.request())
        action = self.send()
        # A private subprocess keeps the extra descriptors out of the
        # test runner. Leave room for admission, but exceed the bounded
        # roster if the owner attempts to prepare an inherited lock.
        helper = """
import os, resource, sys
_, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
resource.setrlimit(resource.RLIMIT_NOFILE, (min(16384, hard) if hard > 0 else 16384, hard))
for _ in range(8192):
    os.set_inheritable(os.open(os.devnull, os.O_RDONLY), True)
os.execv(sys.argv[1], sys.argv[1:])
"""
        if os.sysconf('SC_OPEN_MAX') < 8300:
            import resource
            if 0 < resource.getrlimit(resource.RLIMIT_NOFILE)[1] < 8300:
                self.skipTest("requires a hard descriptor limit above 8300")
        output = subprocess.check_output(
            [sys.executable, "-IBc", helper, terminals.test_pause.HGS, "extension", "provider", "send", "--json"],
            env=self.owner.env, cwd=self.owner.project, input=json.dumps(action).encode(), timeout=12)
        self.assertEqual(json.loads(output), {"status": "refused"})
        self.assertEqual(self.cli("send", action), {"status": "refused"})
        with self.sessions.private_inbox() as db:
            self.assertEqual(db.execute("SELECT remaining FROM delegations WHERE grant_id=?",
                                        (self.grant["grant"],)).fetchone(), (self.approval["limit"] - 1,))
        self.assertFalse((self.owner.root / "answers-codex").exists())

    def test_existing_roster_keys_and_plain_pause_block_authorization(self):
        for field in ("launch_id", "run_id", "session_id"):
            with self.subTest(field=field):
                self.bind(field)
                self.cli("authorize", self.approval, error="occupied")
        self.bind("launch_id")
        self.status("paused")
        self.cli("authorize", self.approval, error="occupied")
        self.status("stopped")
        self.authorize()
        self.attached(self.request())

    def test_removed_member_does_not_hide_another_local_claim(self):
        self.bind("launch_id")
        self.remove_member()
        # A durable handle points at a different member from the launch key.
        with self.db:
            self.handle("m2")
        self.cli("authorize", self.approval, error="occupied")
        with self.db:
            self.db.execute("UPDATE member_handles SET machine=?", (uid(),))
        self.authorize()
        self.attached(self.request())

    def test_unavailable_store_cannot_be_treated_as_an_empty_roster(self):
        self.path.chmod(0o644)
        try:
            self.cli("authorize", self.approval, error="occupied")
        finally:
            self.path.chmod(0o600)
        with self.db:
            self.db.execute("DROP TABLE member_handles")
        self.cli("authorize", self.approval, error="occupied")
        self.assertFalse(self.db.execute("SELECT 1 FROM sqlite_schema WHERE name='member_handles'").fetchone())

    def test_corruption_after_authorization_is_a_durable_refusal(self):
        # A corrupt Teams database can fail at BEGIN IMMEDIATE. Classifying
        # every failure there as lock contention made damaged stores retryable.
        self.authorize()
        self.db.close()
        self.path.write_bytes(b"synthetic unreadable roster")
        start = self.request()
        self.assertEqual(self.cli("start", start), {"status": "refused"})
        self.assertEqual(self.cli("action", self.lookup(start)), {"status": "refused"})
        self.assertEqual(self.path.read_bytes(), b"synthetic unreadable roster")

    def test_member_acquired_after_authorization_fences_attach_until_removed(self):
        self.authorize()
        start = self.request()
        self.bind("session_id")
        self.assertEqual(self.cli("start", start), {"status": "refused"})
        self.remove_member()
        self.assertEqual(self.db.execute("SELECT count(*) FROM member_handles").fetchone()[0], 0)
        self.bind("launch_id")
        self.assertEqual(self.cli("start", start), {"status": "refused"})
        self.attached(self.request())

    def test_member_acquired_after_result_registration_fences_send(self):
        self.authorize()
        self.attached(self.request())
        send = self.send()
        self.bind("run_id")
        self.assertEqual(self.cli("send", send), {"status": "refused"})
        self.status("stopped")
        self.assertEqual(self.cli("send", send), {"status": "refused"})
        self.assertEqual(self.cli("abandon", self.lookup(send))["status"], "abandoned")
        self.assertFalse((self.owner.root / "answers-codex").exists())
        self.submitted(self.send())

    @contextmanager
    def short_writer(self):
        self.db.execute("BEGIN IMMEDIATE")
        release = threading.Timer(0.2, self.db.rollback)
        release.start()
        try:
            yield
        finally:
            release.join()

    def test_short_roster_writer_does_not_consume_a_refusal(self):
        self.authorize()
        with self.short_writer():
            self.attached(self.request())
        send = self.send()
        with self.short_writer():
            self.submitted(send)

    def busy(self, op, action):
        def ledger():
            with self.sessions.private_inbox() as db:
                return db.execute("""SELECT remaining,refusals,
                                     (SELECT count(*) FROM admissions WHERE request=?)
                                     FROM delegations WHERE grant_id=?""",
                                  (action["request"], action["grant"])).fetchone()
        before = ledger()
        self.assertEqual(before[2], 0)
        self.db.execute("BEGIN IMMEDIATE")
        started = time.monotonic()
        try:
            reply = self.cli(op, action)
        finally:
            self.db.rollback()
        self.assertEqual(reply, dict(status="busy", request=action["request"], owner=self.machine))
        # A writer gets the one-second grace period even if it stays busy.
        self.assertGreaterEqual(time.monotonic() - started, 0.9)
        self.assertEqual(self.cli("action", self.lookup(action)), {"status": "absent"})
        self.assertEqual(ledger(), before)

    def test_contended_roster_is_retryable_only_before_owner_admission(self):
        self.authorize()
        start = self.request()
        self.busy("start", start)
        self.attached(start)
        self.attached(start)
        send = self.send()
        self.busy("send", send)
        self.assertEqual(self.cli("receipt", self.lookup(send))["status"], "waiting")
        self.assertFalse((self.owner.root / "answers-codex").exists())
        self.submitted(send)
        with self.sessions.private_inbox() as db:
            rows = db.execute("SELECT operation, request FROM admissions WHERE grant_id=? ORDER BY rowid",
                              (self.grant["grant"],)).fetchall()
            self.assertEqual(rows, [("attach", start["request"]), ("send", send["request"])])
            self.assertEqual(db.execute("SELECT remaining,refusals FROM delegations WHERE grant_id=?",
                                        (self.grant["grant"],)).fetchone(), (6, 0))

    @unittest.skipUnless(hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"),
                         "requires Linux pidfds")
    def test_suspended_send_child_keeps_custody_after_owner_exit(self):
        import ctypes
        import traceback
        import bounded_process

        self.authorize()
        self.attached(self.request())
        send = self.send()
        # A fresh subreaper owns only this send's process tree. The private
        # terminal and test runner stay outside its descendant cleanup.
        supervisor = os.fork()
        if supervisor:
            self.assertEqual(os.waitpid(supervisor, 0)[1], 0)
            self.assertFalse((self.owner.root / "answers-codex").exists())
            return
        result = 1
        tree = bounded_process.Tree(32)
        try:
            self.assertEqual(ctypes.CDLL(None).prctl(36, 1, 0, 0, 0), 0)  # PR_SET_CHILD_SUBREAPER
            self.check_orphan(send)
            result = 0
        except BaseException:
            traceback.print_exc()
        finally:
            try:
                clean = tree.cleanup()
            except BaseException:
                traceback.print_exc()
                clean = False
            os._exit(result if clean else 1)

    def suspend_sender(self, parent, lock, writer):
        import bounded_process

        # Pin only this owner's direct child, after it has opened the state
        # lock. An early observation before exec or during startup can miss
        # the bug where the native CLI closes its inherited sender lock.
        args = ["--expect-machine", self.machine, "send", self.origin["name"], "--session-id",
                self.origin["session_id"], "--delivery-outcome-v2", "--json"]
        expected = list(map(os.fsencode, args))
        deadline = time.monotonic() + 4
        while time.monotonic() < deadline:
            self.assertIsNone(parent.poll())
            for pid in bounded_process.children(parent.pid):
                task = Path("/proc") / str(pid)
                pin = None
                try:
                    pin = os.pidfd_open(pid)
                    if (bounded_process.identity(pid)[0] == parent.pid
                            and (task / "exe").samefile(terminals.test_pause.HGS)
                            and (task / "cmdline").read_bytes().split(b"\0")[1:-1] == expected
                            and any(file.samefile(writer) for file in (task / "fd").iterdir())
                            and any(file.samefile(lock) for file in (task / "fd").iterdir())):
                        signal.pidfd_send_signal(pin, signal.SIGSTOP)
                        return pid, pin
                except (FileNotFoundError, ProcessLookupError):
                    pass  # A transient descriptor can close during the scan.
                if pin is not None:
                    os.close(pin)
            time.sleep(.002)
        self.fail("native send child never reached the private state lock")

    def wait_sender(self, pid, pin, event):
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            result = os.waitid(os.P_PIDFD, pin, event | os.WNOHANG)
            if result is not None:
                self.assertEqual(result.si_pid, pid)
                return
            time.sleep(.005)
        self.fail("send child did not reach expected state")

    def check_orphan(self, send):
        import fcntl
        state = self.owner.root / "state"
        lock = state / "provider-inbox-v1" / f"send-{send['request']}.lock"
        cli = terminals.test_pause.HGS
        with (state / ".lock").open("rb") as writer:
            deadline = time.monotonic() + 3
            while True:
                try:
                    fcntl.flock(writer, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    self.assertLess(time.monotonic(), deadline, "private state writer never released")
                    time.sleep(.005)
            parent = subprocess.Popen([cli, "extension", "provider", "send", "--json"],
                                      env=self.owner.env, cwd=self.owner.project, stdin=subprocess.PIPE,
                                      stdout=subprocess.DEVNULL)
            with parent.stdin:
                parent.stdin.write(json.dumps(send).encode())
            pid, pin = self.suspend_sender(parent, lock, writer.name)
            parent.kill()
            parent.wait(timeout=3)
            self.wait_sender(pid, pin, os.WSTOPPED)
        self.assertEqual(self.cli("revoke", self.grant), {"status": "revoked"})
        with self.sessions.private_inbox() as db, db:
            changed = db.execute("UPDATE admissions SET admitted=1 WHERE request=? AND outcome IS NULL",
                                 (send["request"],))
            self.assertEqual(changed.rowcount, 1)
        lookup = self.lookup(send)
        self.assertEqual(self.cli("action", lookup), {"status": "unknown"})
        signal.pidfd_send_signal(pin, signal.SIGKILL)
        self.wait_sender(pid, pin, os.WEXITED)
        os.close(pin)
        self.assertEqual(self.cli("action", lookup), {"status": "unknown", "inactive": True})
        lock.rename(lock.with_suffix(".original"))
        self.assertEqual(self.cli("action", lookup), {"status": "unknown"})
        lock.touch(mode=0o600, exist_ok=False)
        self.assertEqual(self.cli("action", lookup), {"status": "unknown"})


if __name__ == "__main__":
    unittest.main()
