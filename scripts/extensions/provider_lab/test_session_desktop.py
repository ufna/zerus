"""Installed session operator. The fake owner cannot start a real agent."""
from contextlib import closing, ExitStack
from pathlib import Path
import json
import os
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

if sys.platform in ("linux", "darwin"):
    if __package__:
        from . import session_desktop as manager
    else:
        import session_desktop as manager


WORKROOM = Path(__file__).resolve().parents[3] / "examples/workroom/workroom.py"


ISOLATED = ((sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1")
            or (sys.platform == "darwin" and os.environ.get("ZERUS_LAB_MAC") == "1"))


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "desktop session coordinator")
class Installed(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        home = Path(directory.name).resolve()
        self.root = home / "registry"
        self.scope = dict(folder=str(home), device=str(home.stat().st_dev), inode=str(home.stat().st_ino))
        self.machine = str(uuid.uuid4())
        mocks = ExitStack()
        self.addCleanup(mocks.close)
        mocks.enter_context(patch.object(manager, "_local", return_value=self.machine))
        self.calls = []
        mocks.enter_context(patch.object(manager.Host, "_grant", self.grant))
        mocks.enter_context(patch.object(manager.Host, "_provider", self.owner))
        mocks.enter_context(patch.object(manager.Host, "_run", side_effect=AssertionError("unexpected CLI")))

    def grant(self, row):
        self.calls.append("authorize")
        self.assertEqual(row["machine"], self.machine)
        grant = json.loads(row["approval"])
        self.assertEqual((grant["limit"], len(grant["slots"])), (128, 3))
        # Use the actual prepared record. Registration is still enrolling.
        with closing(manager.Host(self.path(grant["package"]), cli="/unused")) as host, host.db:
            host.db.execute("UPDATE owners SET attempted=1,grant_id=?", (str(uuid.uuid4()),))

    def owner(self, machine, op, data):
        self.assertEqual(machine, self.machine)
        self.calls.append(op)
        if op == "revoke":
            return {"status": "revoked"}
        self.fail(f"unexpected operation {op}")

    def request(self, op, **args):
        return manager.dispatch(self.root, dict(op=op, **args), cli="/unused")

    def path(self, name):
        # The registry is locked by the simulated owner call. Open read-only.
        with closing(manager.sqlite3.connect((self.root / "registry.db").as_uri() + "?mode=ro", uri=True)) as db:
            key, = db.execute("SELECT installation FROM session_packages WHERE id=?", (name,)).fetchone()
        return self.root / ("sessions-" + key)

    def add(self, name="example.workroom"):
        source = WORKROOM.read_text().replace("example.workroom", name)
        return self.request("add", source=source)["providers"][-1]

    def change(self, row, op):
        fields = dict(scope=self.scope, digest=row["digest"]) if op == "enable" else {}
        return self.request(op, id=row["id"], generation=row["generation"], **fields)["providers"]

    def test_reserved_labels_and_unknown_authority_are_refused_before_import(self):
        for name in ("studio.workroom", "zerus.abc", "review.x", "p.0x", "a.x-", "a." + "a" * 41):
            with self.subTest(name=name), self.assertRaisesRegex(manager.Failure, "invalid"):
                self.add(name)
        for key, value in (("targets", 3), ("targets", "8"), ("account", "default"), ("api", "provider.session/2")):
            source = WORKROOM.read_text()
            header, body = source.split("\n", 1)
            meta = json.loads(header.removeprefix(manager.desktop.HEADER))
            meta[key] = value
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("add", source=manager.desktop.HEADER + json.dumps(meta) + "\n" + body)
        self.assertEqual(self.request("list"), {"providers": []})
        self.assertFalse(self.calls)

    def test_display_channel_cannot_arm_or_drive_a_program(self):
        row = self.add()
        self.assertEqual(row["session"], dict(phase="ready", targets=3, expires=None))
        for op in ("enable", "tick", "send", "start", "remove"):
            with self.assertRaises(manager.Failure):
                self.request("display", request=dict(provider=row["id"], op=op))
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.request("enable", id=row["id"], generation=row["generation"], digest=row["digest"])
        self.assertFalse(self.calls)
        self.assertEqual(self.request("display", request=dict(op="list")), {"providers": []})

    def test_recover_precontact_interruption_and_retire_old_timer(self):
        row = self.add()
        original = manager.Host.prepare

        def crash(*args, **kwargs):
            original(*args, **kwargs).close()
            raise InterruptedError

        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            with patch.object(manager.Host, "prepare", side_effect=crash), self.assertRaises(InterruptedError):
                self.change(row, "enable")
            self.assertFalse(self.calls)
            active, = self.change(row, "enable")
            self.assertTrue(active["enabled"])
            stopped, = self.change(active, "disable")
            self.assertEqual(stopped["session"]["phase"], "ended")
            self.assertEqual(self.change(stopped, "remove"), [])
            self.add()
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change(active, "tick")
        self.assertEqual(self.calls, ["authorize", "revoke"])

    def test_lost_second_journal_does_not_prevent_revocation(self):
        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            self.change(self.add("a.one"), "enable")
            self.change(self.add("b.two"), "enable")
        (self.path("b.two") / "operator.db").unlink()
        normal, lost = self.request("list")["providers"]
        self.assertTrue(normal["enabled"])
        self.assertFalse(lost["enabled"])
        self.assertEqual(lost["session"]["phase"], "unavailable")
        self.assertEqual(self.request("display", request=dict(op="list")), {"providers": ["a.one"]})
        for op in ("enable", "remove", "tick"):
            with self.assertRaisesRegex(manager.Failure, "store"):
                self.change(lost, op)
        stopped, _ = self.change(normal, "disable")
        self.assertEqual(stopped["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke"])

    def test_bad_program_cannot_run_or_block_a_different_stop(self):
        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            self.change(self.add("a.one"), "enable")
            _, old = self.change(self.add("b.two"), "enable")
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("UPDATE session_packages SET program=? WHERE id='b.two'", (b"tampered",))
        normal, lost = self.request("list")["providers"]
        self.assertEqual(lost["session"]["phase"], "unavailable")
        with self.assertRaisesRegex(manager.Failure, "store"):
            self.change_tick(old)
        stopped, _ = self.change(normal, "disable")
        self.assertEqual(stopped["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_preview_requires_session_callback_before_authorizing(self):
        source = WORKROOM.read_text().replace("def native_step(", "def missing_step(")
        row, = self.request("add", source=source)["providers"]
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.change(row, "enable")
        self.assertEqual(self.calls, [])
        self.assertEqual(self.request("list"), {"providers": [row]})

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_tick_lease_does_not_admit_a_command_or_drop_membership(self):
        active, = self.change(self.add(), "enable")
        self.assertEqual(self.change_tick(active), {"idle": True})
        page = dict(provider=active["id"], surface="page", selection=None)
        ticket = self.request("display", request=dict(page, op="view"))["token"]
        cmd = dict(page, op="command", token=ticket, id="add", value="one")
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, host._lock():
            groups = self.request("display", request=dict(op="groups", provider=active["id"]))
            self.assertEqual(groups, {"status": "busy", "generation": host.generation})
            self.assertEqual(self.request("display", request=cmd), {"status": "stale"})
        self.assertEqual(self.request("display", request=cmd), {"status": "stale"})
        self.assertEqual(self.calls, ["authorize"])

    def change_tick(self, active):
        return self.request("tick", id=active["id"], generation=active["generation"])
