"""Reopen the desktop store in a fresh native process for every operation."""

from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from editions import Publisher, tool_path
from loopback import Mirror
from repository import Repository
from serve import rendezvous


@unittest.skipUnless(os.environ.get("ZERUS_LAB_SESSION_TEST") == "1", "run.sh compare")
class SavedClientTests(unittest.TestCase):
    def setUp(self):
        self.home = Path(self.enterContext(TemporaryDirectory()))
        self.author = Publisher()
        self.repo = Repository()
        self.first = self.author.issue(tool_path(), 40)
        self.initial = self.repo.publish(self.first)
        self.source = sha256(self.repo.bootstrap + self.author.key.encode()).hexdigest()

    def call(self, action, **args):
        tool = tool_path().with_name("repository-session")
        reply = subprocess.run(
            [tool, self.home], input=json.dumps(dict(action=action, **args)).encode(),
            stdout=subprocess.PIPE, timeout=15, check=True,
        )
        return json.loads(reply.stdout)

    def enroll(self):
        self.assertIsNone(self.call("status"))
        with Mirror(self.initial) as server, rendezvous(
            self.home, server.connection(self.repo.bootstrap, self.author.key)
        ):
            view = self.call("preview")
            self.assertEqual(view["source"], self.source)
            self.assertFalse(view["saved"])
            self.assertEqual(view["text"].encode(), self.first)
            self.assertIsNone(self.call("status"))
            identity = self.call("remember", source=self.source, text=view["text"])
            self.assertEqual(identity["source"], self.source)
            self.assertEqual(identity["lastAccepted"], 40)
            self.assertRegex(identity["revision"], r"^[0-9a-f]{64}$")
            server.requests.clear()
            stale = self.call("recheck", source=self.source, saved=False)
            self.assertEqual(stale, {"error": "changed"})
            self.assertEqual(server.requests, [])
        self.assertEqual(self.call("status"), identity)
        return identity

    def test_restart_rotation_history_rollback_revocation_and_offline_forget(self):
        self.enroll()
        second = self.author.issue(tool_path(), 41)
        self.repo.rotate_root()
        current = self.repo.publish(second)
        with Mirror(current) as server, rendezvous(
            self.home, server.connection(self.repo.bootstrap, self.author.key)
        ):
            view = self.call("recheck", source=self.source, saved=True)
            self.assertTrue(view["saved"])
            self.assertEqual(view["text"].encode(), second)
            state = self.home / "test-repository" / "state.json"
            before = state.stat()
            self.assertEqual(self.call("preview"), view)
            after = state.stat()
            self.assertEqual((before.st_ino, before.st_mtime_ns), (after.st_ino, after.st_mtime_ns))
        checkpoint = {"source": self.source, "lastAccepted": 41, "revision": view["revision"]}
        self.assertEqual(self.call("status"), checkpoint)
        with Mirror(self.initial) as server, rendezvous(
            self.home, server.connection(self.repo.bootstrap, self.author.key)
        ):
            self.assertEqual(self.call("preview"), {"error": "metadata"})
            self.assertFalse(any(path.startswith("/targets/") for path in server.requests))
            server.files = self.repo.publish(second, revoke=True)
            self.assertEqual(self.call("preview"), {"error": "delegation"})
            server.files = current
            self.assertEqual(self.call("preview"), {"error": "metadata"})
        revoked = self.call("status")
        self.assertEqual(revoked["lastAccepted"], checkpoint["lastAccepted"])
        self.assertNotEqual(revoked["revision"], checkpoint["revision"])
        self.assertEqual(self.call("forget", current=checkpoint), {"error": "changed"})
        self.assertEqual(self.call("status"), revoked)
        self.assertIsNone(self.call("forget", current=revoked))
        self.assertIsNone(self.call("status"))

    def test_recovery_verifies_an_independent_anchor_and_exact_later_offer(self):
        current = self.enroll()
        repo, author = Repository(), Publisher()
        source = sha256(repo.bootstrap + author.key.encode()).hexdigest()
        args = dict(current=current, replacement=source)
        with Mirror(repo.publish(author.issue(tool_path(), 40))) as server, rendezvous(
            self.home, server.connection(repo.bootstrap, author.key)
        ):
            self.assertEqual(self.call("candidate", current=current, replacement="0" * 64), {"error": "changed"})
            self.assertEqual(server.requests, [])
            self.assertEqual(self.call("candidate", **args), {"error": "changed"})
            payload = author.issue(tool_path(), 42)
            server.files = repo.publish(payload)
            server.requests.clear()
            unseen = self.call("recover", **args, edition=42, digest=sha256(payload).hexdigest())
            self.assertEqual(unseen, {"error": "changed"})
            self.assertEqual(server.requests, [])
            offer = self.call("candidate", **args)
            self.assertEqual(offer["source"], source)
            self.assertEqual(offer["publicKey"], author.key)
            self.assertEqual(offer["lastAccepted"], 42)
            self.assertEqual(self.call("recover", **args, edition=42, digest="0" * 64), {"error": "changed"})
            self.assertEqual(self.call("status"), current)
            server.files = repo.publish(author.issue(tool_path(), 43))
            stale = self.call("recover", **args, edition=42, digest=offer["digest"])
            self.assertEqual(stale, {"error": "changed"})
            self.assertEqual(self.call("status"), current)
            offer = self.call("candidate", **args)
            updated = self.call("recover", **args, edition=43, digest=offer["digest"])
            self.assertEqual((updated["source"], updated["lastAccepted"]), (source, 43))
            self.assertEqual(self.call("preview")["revision"], updated["revision"])
        self.assertEqual(self.call("status"), updated)
        self.assertEqual(self.call("forget", current=current), {"error": "changed"})

    def test_either_changed_anchor_refuses_before_contact(self):
        current = self.enroll()
        for root, key in [(Repository().bootstrap, self.author.key), (self.repo.bootstrap, Publisher().key)]:
            with Mirror(self.initial) as server, rendezvous(self.home, server.connection(root, key)):
                self.assertEqual(self.call("preview"), {"error": "changed"})
                self.assertEqual(server.requests, [])
        self.assertEqual(self.call("status"), current)

    def test_updated_repository_cannot_be_remembered_from_stale_offer(self):
        with Mirror(self.initial) as server, rendezvous(
            self.home, server.connection(self.repo.bootstrap, self.author.key)
        ):
            request = dict(source=self.source, text=self.first.decode())
            self.assertEqual(self.call("remember", **request), {"error": "changed"})
            offer = self.call("preview")
            server.requests.clear()
            altered = self.call("remember", source=self.source, text=offer["text"] + " ")
            self.assertEqual(altered, {"error": "changed"})
            self.assertEqual(server.requests, [])
            server.files = self.repo.publish(self.author.issue(tool_path(), 41))
            stale = self.call("remember", source=self.source, text=offer["text"])
            self.assertEqual(stale, {"error": "changed"})
            self.assertIsNone(self.call("status"))
