"""Fixture lifetime and commands, always using an isolated replacement home."""

import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import select
import signal
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from fixtures import Expired, MAX_BUNDLE
from review import Refused, refresh
from serve import _fixture, rendezvous


class FixtureTests(unittest.TestCase):
    def setUp(self):
        self.home = Path(self.enterContext(TemporaryDirectory()))
        self.lab = self.home / ".zerus-extension-lab"
        self.saved = self.home / ".zerus-extension-fixture"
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

    def start_fixture(self, *, saved=False, recovery=False, edition=40, revoked=False):
        args = [sys.executable, "-B", "-W", "error", Path(__file__).with_name("serve.py")]
        if recovery:
            args.append("--recovery")
        elif saved:
            args.append("--saved")
        self.child = self.enterContext(subprocess.Popen(
            args,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
            env={**os.environ, "HOME": str(self.home)},
        ))
        self.addCleanup(self.child.kill)
        self.command("ready", edition, revoked)

    def command(self, name, edition, revoked=False, *, status=None):
        if name != "ready":
            self.child.stdin.write(name.encode() + b"\n")
        self.assertTrue(select.select([self.child.stdout], [], [], 10)[0])
        reply = json.loads(self.child.stdout.readline(256))
        if name == "ready":
            config = json.loads(self.path.read_bytes())
            self.bootstrap = bytes.fromhex(config["bootstrap"])
            self.publisher = config["publisherKey"]
            self.origin = f"http://127.0.0.1:{config['port']}"
            self.source = sha256(self.bootstrap + self.publisher.encode("ascii")).hexdigest()
        self.assertEqual(reply, {
            "status": status or name, "edition": edition, "revoked": revoked, "source": self.source,
        })
        if name == "quit":
            self.assertEqual(self.child.wait(timeout=5), 0)
            self.assertFalse(self.lab.exists())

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
        self.assertFalse(self.saved.exists())

    def test_recovery_fixture_has_independent_durable_keys_and_history(self):
        self.start_fixture(saved=True)
        old = self.source
        self.command("quit", 40)
        self.start_fixture(recovery=True, edition=42)
        new = self.source
        self.assertNotEqual(old, new)
        self.command("update", 43)
        self.command("quit", 43)
        self.start_fixture(saved=True)
        self.assertEqual(self.source, old)
        self.command("quit", 40)
        self.start_fixture(recovery=True, edition=43)
        self.assertEqual(self.source, new)
        self.command("quit", 43)

    def test_persistent_mirror_replay_never_rewinds_the_cursor(self):
        cache = self.home / "client"
        cache.mkdir(mode=0o700)

        def review():
            return json.loads(refresh(cache, self.origin, self.bootstrap, self.publisher))["sequence"]

        self.start_fixture(saved=True)
        source = self.source
        bundle = (self.saved / "initial.json").read_bytes()
        self.assertLessEqual(len(bundle), MAX_BUNDLE)
        self.assertEqual(stat.S_IMODE(self.saved.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE((self.saved / "initial.json").stat().st_mode), 0o600)
        self.assertEqual(review(), 40)
        self.command("revoke", 40, status="error")
        self.command("update", 41)
        self.assertEqual(review(), 41)
        self.command("update", 41, status="error")
        self.command("replay", 40)
        with self.assertRaisesRegex(Refused, "metadata"):
            review()
        self.command("quit", 40)

        self.start_fixture(saved=True, edition=41)
        self.assertEqual(self.source, source)
        self.assertEqual(review(), 41)
        self.command("revoke", 41, True)
        with self.assertRaisesRegex(Refused, "delegation"):
            review()
        self.command("quit", 41, True)

        self.start_fixture(saved=True, edition=41, revoked=True)
        self.assertEqual(self.source, source)
        self.command("replay", 40)
        self.command("restore", 41, True)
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
        self.assertEqual((self.saved / "restored.json").read_bytes(), bundle)

    def test_expiry_stops_running_fixture_and_refuses_a_restart(self):
        self.start_fixture(saved=True)
        self.child.send_signal(signal.SIGALRM)
        self.assertEqual(self.child.wait(timeout=5), 1)
        self.assertEqual(json.loads(self.child.stdout.readline()), {"status": "error", "reason": "expired"})
        self.assertFalse(self.path.exists())
        with patch("fixtures.time.time", return_value=253402300799), self.assertRaises(Expired):
            with _fixture(self.home, True):
                self.fail("Restarted expired bundle")

    def test_saved_authority_cannot_be_replaced_silently(self):
        def refused():
            with self.assertRaises((ValueError, OSError)), _fixture(self.home, True):
                self.fail("Opened an unsafe bundle")
            self.assertFalse(self.path.exists())

        with _fixture(self.home, True):
            refused()  # A second writer cannot select the next stage.
        path = self.saved / "initial.json"
        original = path.read_bytes()
        path.chmod(0o644)
        refused()
        path.chmod(0o600)
        link = self.home / "link"
        link.hardlink_to(path)
        refused()
        link.unlink()
        for invalid in [original[:-5], b"x" * (MAX_BUNDLE + 1)]:
            path.write_bytes(invalid)
            refused()
            self.assertEqual(path.read_bytes(), invalid)
        path.unlink()
        refused()  # A lost bundle must not generate a new identity.
        link.write_bytes(original)
        path.symlink_to(link)
        refused()
        self.assertTrue(path.is_symlink())

    def test_termination_cleans_up_anchors(self):
        self.start_fixture()
        self.child.terminate()
        self.assertEqual(self.child.wait(timeout=5), 0)
        self.assertFalse(self.lab.exists())
