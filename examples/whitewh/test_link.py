"""Controller checks at the boundaries between approval, disclosure and execution."""
from dataclasses import replace
import os
from pathlib import Path
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import link
import offload
import runner
import test_link_flow
import test_runner
import worker


@unittest.skipUnless(sys.platform == "linux", "Linux controller")
class Channel(unittest.TestCase):
    def test_strict_alias_and_profile(self):
        peer = link.Peer("build-west", "a" * 64)
        cmd = link._argv(peer)
        self.assertIn("-oStrictHostKeyChecking=yes", cmd)
        self.assertIn("-oBatchMode=yes", cmd)
        self.assertEqual(cmd[-2:], ["--", "build-west"])
        for name in ("", "-option", "build host", "name@host", "a\nb", "host:22", "a" * 64):
            with self.subTest(name=name), self.assertRaises(runner.ReviewError):
                link._route(replace(peer, alias=name))
        with tempfile.TemporaryDirectory() as d:
            config = Path(d).resolve() / "profile"
            config.write_text("Host build-west\n")
            config.chmod(0o600)
            peer = replace(peer, profile=config)
            old = link._route(peer)
            self.assertNotIn(str(config), runner.canonical(old).decode())
            config.write_text("Host build-east\n")
            self.assertNotEqual(old, link._route(peer))
            config.chmod(0o644)
            with self.assertRaises(runner.ReviewError):
                link._route(peer)

    def test_response_must_be_one_bounded_canonical_frame(self):
        for raw in (b"{}", b"[]\n", b'{"a":1, "b":2}\n', b'{"a":1,"a":2}\n', b"{}\n{}\n",
                    b'{"payload":"' + b"x" * 32768 + b'"}\n'):
            with self.subTest(size=len(raw)), tempfile.TemporaryFile() as f:
                f.write(raw)
                f.seek(0)
                with self.assertRaises((runner.ReviewError, ValueError)):
                    link._read(SimpleNamespace(stdout=f), time.monotonic() + 1)

    def test_no_wait_on_past_deadline(self):
        r, w = os.pipe()
        with os.fdopen(r, "rb") as reader, os.fdopen(w, "wb"):
            with self.assertRaises(runner.ReviewError):
                link._read(SimpleNamespace(stdout=reader), time.monotonic() - 1)


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated worker")
class Authority(unittest.TestCase):
    def setUp(self):
        self.f = test_link_flow.LinkFlow()
        self.addCleanup(self.f.doCleanups)
        self.f.setUp()

    def test_plan_cannot_expand_or_reorder_steps(self):
        f = self.f
        read = link._read

        def changed(proc, deadline):
            answer = read(proc, deadline)
            if "scope" in answer:
                answer["scope"]["steps"].reverse()
                answer["scopeSha256"] = runner._digest(answer["scope"])
            return answer

        with patch.object(link, "_read", changed), self.assertRaises(runner.ReviewError):
            link.send(*f.args, f.approval())
        self.assertEqual(f.status()["status"], "unconfirmed")
        self.assertFalse(list(f.node.glob("*.admitted")))

    def test_revoke_after_upload_before_run(self):
        f = self.f
        read = link._read

        def revoked(proc, deadline):
            answer = read(proc, deadline)
            if "scope" in answer:
                f.host.revoke()
            return answer

        with patch.object(link, "_read", revoked), self.assertRaises(runner.ReviewError):
            link.send(*f.args, f.approval())
        self.assertFalse(list(f.node.glob("*.admitted")))
        self.assertNotIn("receipt", f.status())

    def test_local_replacement_never_reaches_peer(self):
        f = self.f
        issue = offload.issue

        def changed(*args, **kwargs):
            req = issue(*args, **kwargs)
            (f.out / "source.tar").write_bytes(b"other")
            return req

        with patch.object(offload, "issue", changed), patch.object(link, "_write") as send:
            with self.assertRaises(runner.ReviewError):
                link.send(*f.args, f.approval())
            send.assert_not_called()

    def test_manual_settlement_cannot_skip_original_channel(self):
        f = self.f
        saved = f.lose_reply()
        proof = worker.status(f.node, saved["request"])
        with self.assertRaisesRegex(runner.ReviewError, "wrong_transfer_channel"):
            offload.settle(f.host, f.job, proof, proof["receipt"]["workerScopeSha256"], proof["evidenceSha256"])
        self.assertEqual(f.status(), saved)

    def test_changed_profile_stops_before_connecting(self):
        f = self.f
        profile = f.out.parent / "profile"
        profile.write_text("Host buildbox\n")
        profile.chmod(0o600)
        peer = replace(f.peer, profile=profile)
        args = f.host, f.job, peer, f.until, f.out
        expected = link.plan(*args)["scopeSha256"]
        profile.write_text("Host other\n")
        with self.assertRaises(runner.ReviewError):
            link.send(*args, expected)
        f.launch.assert_not_called()
        self.assertEqual(f.status()["status"], "missing")


if __name__ == "__main__":
    unittest.main()
