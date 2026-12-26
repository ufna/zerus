"""Fixture lifetime and commands, always using an isolated replacement home."""

import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import select
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from review import Refused, refresh
from serve import rendezvous


class FixtureTests(unittest.TestCase):
    def setUp(self):
        self.home = Path(self.enterContext(TemporaryDirectory()))
        self.lab = self.home / ".zerus-extension-lab"
        self.path = self.lab / "connection.json"
        self.connection = {"schema": 1, "port": 1234, "bootstrap": "ab", "publisherKey": "cd" * 32}
        self.session = self.lab / ("session-" + sha256(b"\xab").hexdigest())

    def test_existing_paths_are_never_reused_or_followed(self):
        def refused():
            with self.assertRaises(OSError), rendezvous(self.home, self.connection):
                self.fail("Opened an existing fixture")

        self.lab.symlink_to(self.home)
        refused()
        self.lab.unlink()
        self.lab.mkdir()
        self.lab.chmod(0o755)
        refused()
        self.lab.chmod(0o700)
        self.session.mkdir(mode=0o700)
        refused()
        self.assertTrue(self.session.is_dir())
        self.session.rmdir()
        self.path.symlink_to(self.home / "other")
        refused()
        self.assertTrue(self.path.is_symlink())
        self.assertFalse((self.home / "other").exists())
        self.path.unlink()
        self.path.write_bytes(b"existing")
        refused()
        self.assertEqual(self.path.read_bytes(), b"existing")
        self.assertFalse(self.session.exists())

    def test_cleanup_removes_only_owned_files_even_on_failure(self):
        unknown = self.session / "extra"
        with self.assertRaisesRegex(RuntimeError, "test"), rendezvous(self.home, self.connection):
            unknown.touch()
            (self.session / "state.json").touch(mode=0o600)
            (self.session / "writer.lock").touch(mode=0o600)
            self.path.unlink()
            self.path.write_bytes(b"replacement")
            raise RuntimeError("test")
        self.assertEqual(self.path.read_bytes(), b"replacement")
        self.assertEqual(list(self.session.iterdir()), [unknown])

    def test_active_writer_and_linked_data_survive_shutdown(self):
        writer = self.session / "writer.lock"
        state = self.session / "state.json"
        with rendezvous(self.home, self.connection):
            writer.touch(mode=0o600)
            state.symlink_to(self.home)
        self.assertTrue(state.is_symlink())
        state.unlink()
        self.session.rmdir()
        with rendezvous(self.home, self.connection):
            writer.touch(mode=0o600)
            state.touch(mode=0o600)
            lock = self.enterContext(writer.open("r+"))
            fcntl.flock(lock, fcntl.LOCK_EX)
        self.assertTrue(writer.exists())
        self.assertTrue(state.exists())
        self.assertFalse(self.path.exists())

    def start_fixture(self):
        self.child = self.enterContext(subprocess.Popen(
            [sys.executable, "-B", "-W", "error", Path(__file__).with_name("serve.py")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
            env={**os.environ, "HOME": str(self.home)},
        ))
        self.addCleanup(self.child.kill)
        self.command("ready", 40)

    def command(self, name, edition, revoked=False):
        if name != "ready":
            self.child.stdin.write(name.encode() + b"\n")
        self.assertTrue(select.select([self.child.stdout], [], [], 10)[0])
        self.assertEqual(json.loads(self.child.stdout.readline(256)), {
            "status": name, "edition": edition, "revoked": revoked,
        })

    def test_interactive_mirror(self):
        self.start_fixture()
        config = json.loads(self.path.read_bytes())
        self.assertEqual(set(config), {"schema", "port", "bootstrap", "publisherKey"})
        self.assertEqual(config["schema"], 1)
        bootstrap = bytes.fromhex(config["bootstrap"])
        session = self.lab / ("session-" + sha256(bootstrap).hexdigest())
        for path, mode in [(self.lab, 0o700), (session, 0o700), (self.path, 0o600)]:
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), mode)
        cache = self.home / "client"
        cache.mkdir(mode=0o700)

        def review():
            origin = f"http://127.0.0.1:{config['port']}"
            return json.loads(refresh(cache, origin, bootstrap, config["publisherKey"]))["sequence"]

        self.assertEqual(review(), 40)
        self.command("update", 41)
        self.assertEqual(review(), 41)
        self.command("revoke", 41, revoked=True)
        with self.assertRaisesRegex(Refused, "delegation"):
            review()
        self.command("restore", 41)
        self.assertEqual(review(), 41)
        for fault in ("cut", "tamper"):
            self.command(fault, 41)
            with self.assertRaisesRegex(Refused, "download"):
                review()
        self.command("restore", 41)
        self.assertEqual(review(), 41)
        self.command("quit", 41)
        self.assertEqual(self.child.wait(timeout=5), 0)
        self.assertFalse(self.lab.exists())

    def test_termination_cleans_up_anchors(self):
        self.start_fixture()
        self.child.terminate()
        self.assertEqual(self.child.wait(timeout=5), 0)
        self.assertFalse(self.lab.exists())
