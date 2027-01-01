"""Private desktop preview storage and Unix endpoint recovery."""

from contextlib import closing, contextmanager
from hashlib import sha256
import os
from pathlib import Path
import select
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import unittest

if os.name == "posix":
    if __package__:
        from . import gateway
    else:
        import gateway


@unittest.skipUnless(os.name == "posix", "private Unix sockets")
class GatewayTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.state = self.root / gateway.STORE
        self.path = self.root / "p"
        self.other = self.root / "another"
        self.program = self.root / "fixture.py"
        self.program.write_bytes(b'API = {"view": 1}\n')

    @contextmanager
    def launch(self, path):
        digest = sha256(self.program.read_bytes()).hexdigest()
        command = [sys.executable, "-B", str(Path(gateway.__file__).resolve()),
                   "--socket", str(path), "--trusted-portable",
                   "--provider", "example.reader", str(self.program), digest]
        with subprocess.Popen(command, cwd=self.root, env={}, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            try:
                self.assertTrue(select.select([child.stdout], [], [], 10)[0], "startup timeout")
                if child.stdout.readline(128) != b"ready\n":
                    self.fail(child.communicate(timeout=5)[1].decode(errors="replace"))
                self.assertEqual(gateway.connect(path, {"op": "list"}),
                                 {"providers": ["example.reader"]})
                yield child
            finally:
                if child.poll() is None:
                    child.kill()
                child.wait(timeout=5)

    def activation(self):
        with closing(sqlite3.connect(self.state / "preview.db")) as db:
            return db.execute("SELECT activation FROM provider_heads").fetchone()[0]

    def test_oversized_frame_never_connects_even_to_a_missing_socket(self):
        with self.assertRaises(gateway.channel.ProtocolError):
            gateway.connect(self.path, {"op": "list", "value": "a" * gateway.channel.MAX_BYTES})

    def test_only_the_document_crosses_the_large_command_socket_and_worker(self):
        self.program.write_text(r'''
API = {"view": 1, "command": 1, "input.document": 1}
def view(path, event):
    assert event["features"] == ["input.document/1"]
    return dict(revision=1, title="Reader", rows=[], actions=[
        dict(id="read", label="Read", input="Text", document=dict(maxBytes=65536))])
def command(path, event):
    assert set(event) == {"surface", "selection", "revision", "request", "id", "features", "document"}
    assert event["features"] == ["input.document/1"]
    assert event["id"] == "read" and event["document"] == '"\\\r\n' * 16384
    return dict(status="applied")
''')
        with self.launch(self.path):
            page = dict(provider="example.reader", surface="page", selection=None)
            view = gateway.connect(self.path, dict(page, op="view"))
            action = dict(page, op="command", id="read", token=view["token"])
            document = '"\\\r\n' * 16384
            for bad in (dict(action, value=document), dict(action, document=document + "x"),
                        dict(action, document=document, value="x"), dict(action, op="outcome", document=document),
                        dict(action, document=document, surface="tab", selection="2" * 32),
                        dict(action, id="a" * 4096, document=document)):
                with self.assertRaises(gateway.channel.ProtocolError):
                    gateway.connect(self.path, bad)
            command = dict(action, document=document)
            self.assertEqual(gateway.connect(self.path, command), dict(status="applied"))
            self.assertEqual(gateway.connect(self.path, command), dict(status="stale"))
            self.assertEqual(gateway.connect(self.path, dict(page, op="outcome", token=view["token"])),
                             dict(status="applied"))

    def test_sigkill_recovery_and_different_socket_keep_one_installation(self):
        for name in ("bridge.lock", "preview.db", "state"):
            (self.root / name).write_bytes(b"unrelated")
        with self.launch(self.path) as first:
            activation = self.activation()
        self.assertEqual(first.returncode, -signal.SIGKILL)
        self.assertTrue(self.path.is_socket())
        with self.launch(self.path):
            self.assertEqual(self.activation(), activation)
        with self.launch(self.other) as last:
            self.assertFalse(self.path.exists())
            self.assertEqual(self.activation(), activation)
            last.send_signal(signal.SIGINT)
            self.assertEqual(last.wait(timeout=5), 0)
        self.assertFalse(self.other.exists())
        for name in ("bridge.lock", "preview.db", "state"):
            self.assertEqual((self.root / name).read_bytes(), b"unrelated")

    def test_existing_owner_and_unrelated_stale_socket_are_preserved(self):
        with gateway.serve_at(self.path):
            before = self.path.lstat()
            for name in (self.path, self.other):
                with self.assertRaises(BlockingIOError), gateway.serve_at(name):
                    self.fail("concurrent owner")
            self.assertTrue(os.path.samestat(before, self.path.lstat()))
            self.assertFalse(self.other.exists())
        with socket.socket(socket.AF_UNIX) as unrelated:
            unrelated.bind(str(self.path))
        before = self.path.lstat()
        with self.assertRaises(OSError), gateway.serve_at(self.path):
            self.fail("took unknown endpoint")
        self.assertTrue(os.path.samestat(before, self.path.lstat()))

    def test_replacements_survive_recovery_and_normal_shutdown(self):
        with self.launch(self.path):
            pass
        with socket.socket(socket.AF_UNIX) as unrelated:
            unrelated.bind(str(self.other))
        self.other.replace(self.path)
        before = self.path.lstat()
        with gateway.serve_at(self.other):
            self.assertTrue(os.path.samestat(before, self.path.lstat()))
            self.other.unlink()
            self.other.symlink_to(self.path)
        self.assertTrue(self.other.is_symlink())
        self.assertTrue(os.path.samestat(before, self.path.lstat()))

    def test_matching_record_with_a_live_listener_is_insufficient(self):
        with socket.socket(socket.AF_UNIX) as live:
            live.bind(str(self.path))
            live.listen(1)
            previous = (self.path.name, gateway._identity(self.path))
            with self.assertRaises(ValueError):
                gateway._recover(self.root, previous)
            self.assertTrue(self.path.is_socket())

    def test_require_absolute_private_directory_and_no_linked_storage(self):
        with self.assertRaises(ValueError), gateway.serve_at(Path("relative")):
            self.fail("relative")
        self.root.chmod(0o755)
        with self.assertRaises(ValueError), gateway.serve_at(self.path):
            self.fail("public directory")
        self.root.chmod(0o700)
        self.other.symlink_to(self.root)
        with self.assertRaises(ValueError), gateway.serve_at(self.other / "endpoint"):
            self.fail("linked parent")
        self.state.symlink_to(self.root)
        with self.assertRaises(ValueError), gateway.serve_at(self.path):
            self.fail("linked store")

    def test_existing_unowned_private_database_is_never_initialized(self):
        self.state.mkdir(mode=0o700)
        (self.state / "state").mkdir(mode=0o700)
        for name in ("owner.lock", "preview.db"):
            (self.state / name).touch(mode=0o600)
        with self.assertRaises(ValueError), gateway.serve_at(self.path):
            self.fail("no identity")
        self.assertEqual((self.state / "preview.db").read_bytes(), b"")

    def test_truncated_ledger_keeps_its_inode_but_cannot_be_readmitted(self):
        with gateway.serve_at(self.path):
            pass
        database = self.state / "preview.db"
        database.write_bytes(b"")
        with self.assertRaises(sqlite3.DatabaseError), gateway.serve_at(self.path):
            self.fail("reset the preview database")
        self.assertEqual(database.read_bytes(), b"")

    def test_replaced_database_or_state_refuses_before_writing(self):
        with gateway.serve_at(self.path):
            pass
        for name in ("state", "preview.db", "owner.lock", "preview.db-journal"):
            with self.subTest(name=name):
                path = self.state / name
                if path.exists():
                    path.rename(self.other)
                path.symlink_to(self.root)
                with self.assertRaises((ValueError, OSError)), gateway.serve_at(self.path):
                    self.fail("symlink accepted")
                self.assertTrue(path.is_symlink())
                path.unlink()
                if self.other.exists():
                    self.other.rename(path)
        database = self.state / "preview.db"
        database.rename(self.other)
        database.touch(mode=0o600)
        with self.assertRaises(ValueError), gateway.serve_at(self.path):
            self.fail("replaced database accepted")
        self.assertEqual(database.read_bytes(), b"")


if __name__ == "__main__":
    unittest.main()
