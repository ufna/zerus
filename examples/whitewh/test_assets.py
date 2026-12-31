"""Disposable asset packs. Real command tests require the usual Bubblewrap opt-in."""

from contextlib import ExitStack
from dataclasses import replace
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

import test_runner as fixtures
from runner import ReviewError, assets
import runner


CHECK_PACK = b"""
from pathlib import Path
root = Path('/assets')
assert sorted(p.name for p in root.iterdir()) == ['textures']
asset = root / 'textures/room.bin'
assert asset.stat().st_size == 17 * 1024 * 1024
with asset.open('rb') as data:
    data.seek(-1, 2)
    assert data.read() == b'X'
for path in (asset, root / 'other'):
    try:
        path.write_bytes(b'changed')
    except OSError:
        pass
    else:
        raise AssertionError('writable asset mount')
"""


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Assets(unittest.TestCase):
    def setUp(self):
        test = self.case = fixtures.Runner()
        self.addCleanup(test.doCleanups)
        test.setUp()
        self.pack = test.root.parent / "asset-pack"
        self.pack.mkdir(mode=0o700)
        self.index = self.pack / ".whitewh-assets"
        self.index.write_bytes(b"textures/room.bin\n")
        self.item = self.pack / "textures/room.bin"
        self.item.parent.mkdir()
        self.item.write_bytes(b"fixture asset")
        self.job = replace(test.job, assets=self.pack)

    def review(self, path=None):
        return assets.review(replace(self.job, assets=path or self.pack), self.case.root)[0]

    def test_explicit_private_membership_and_bounds(self):
        for path in (Path("relative"), self.case.repo, self.case.root, self.case.root / "private",
                     self.pack / "..", self.case.root.parent):
            with self.subTest(path=path), self.assertRaises(ReviewError):
                self.review(path)
        self.pack.chmod(0o755)
        with self.assertRaisesRegex(ReviewError, "unsafe_asset_directory"):
            self.review()
        self.pack.chmod(0o700)
        before = self.index.read_bytes()
        for index in (b"", before * 2, b"../secret\n", b".git/config\n", b"/home/example/room.bin\n",
                      b"p/q/r/s/t.bin\n", b"dir\\escape\n", b"\xff\n",
                      b"".join(f"a{i}.bin\n".encode() for i in range(33))):
            self.index.write_bytes(index)
            with self.subTest(index=index), self.assertRaises(ReviewError):
                self.review()
        self.index.write_bytes(before)
        (self.item.parent / "extra").write_bytes(b"never disclose")
        with self.assertRaisesRegex(ReviewError, "asset_membership"):
            self.review()
        (self.item.parent / "extra").unlink()
        with self.item.open("wb") as stream:
            stream.truncate(assets.MAX_BYTES + 1)
        with self.assertRaisesRegex(ReviewError, "asset_limit"):
            self.review()

    def test_refuse_links_pipes_and_executable_inputs(self):
        saved = self.case.root.parent / "outside"
        self.item.rename(saved)
        for setup in (lambda: self.item.symlink_to(saved), lambda: os.link(saved, self.item),
                      lambda: os.mkfifo(self.item)):
            setup()
            with self.assertRaisesRegex(ReviewError, "unsafe_asset"):
                self.review()
            self.item.unlink()
        saved.rename(self.item)
        self.item.chmod(0o700)
        with self.assertRaisesRegex(ReviewError, "unsafe_asset"):
            self.review()
        self.item.chmod(0o600)
        for path in (self.index, self.item.parent, self.pack):
            path.rename(saved)
            path.symlink_to(saved)
            with self.subTest(path=path), self.assertRaises(ReviewError):
                self.review()
            path.unlink()
            saved.rename(path)
        (self.pack / ".git").mkdir()
        with self.assertRaisesRegex(ReviewError, "external_assets_required"):
            self.review()

    def test_seals_and_private_manifest(self):
        with ExitStack() as stack:
            review, handles = assets.review(self.job, self.case.root, stack)
            self.assertEqual(self.review(), review)
            self.assertEqual(review["files"], [dict(path="textures/room.bin", bytes=13,
                                                      sha256=hashlib.sha256(b"fixture asset").hexdigest())])
            self.assertEqual(review["manifestSha256"], hashlib.sha256(runner.canonical(review["files"])).hexdigest())
            fd = handles["textures/room.bin"]
            self.assertNotIn(str(self.pack), json.dumps(review))
            for operation in (lambda: os.ftruncate(fd, 0), lambda: os.pwrite(fd, b"X", 0)):
                with self.assertRaises(PermissionError):
                    operation()
            self.item.write_bytes(b"different now")
            self.assertEqual(os.pread(fd, 100, 0), b"fixture asset")
            with self.assertRaisesRegex(ReviewError, "changed_assets"):
                assets.check(self.pack, review)
        with self.assertRaises(OSError):
            os.fstat(fd)

    @fixtures.isolated
    def test_asset_transport_probe_refuses_before_reservation(self):
        test = self.case
        with patch.object(runner.sandbox, "_with_assets", side_effect=ReviewError("unsupported")) as probe:
            with self.assertRaisesRegex(ReviewError, "sandbox_unavailable"):
                test.execute(self.job)
        command, data, handles, *_ = probe.call_args.args
        self.assertIn("--ro-bind-data", command)
        self.assertEqual(list(handles), ["textures/room.bin"])
        self.assertEqual(data, b"null")
        self.assertEqual(runner.status(test.root, test.ticket), {"status": "missing"})
        with self.assertRaises(OSError):
            os.fstat(next(iter(handles.values())))

    @fixtures.isolated
    def test_cli_build_and_test_share_a_large_read_only_asset_and_verdict_reuse_checks_it(self):
        test = self.case
        with self.item.open("wb") as data:
            data.seek((17 << 20) - 1)
            data.write(b"X")
        for name in ("pack.py", "check.py"):
            script = test.repo / name
            script.write_bytes(CHECK_PACK + script.read_bytes())
        test.commit()
        job = replace(self.job, head=test.head)
        test.spec["cacheSeconds"] = 3600
        test.save()

        def cli(verb, *extra):
            command = [sys.executable, "-IB", runner.__file__, verb, "--operator", str(test.root),
                       "--repo", str(test.repo), "--head", job.head, "--recipe", str(test.recipe),
                       "--base", job.base, "--ticket", job.ticket, "--assets", str(self.pack), *extra]
            return json.loads(subprocess.check_output(command, timeout=30))

        review = cli("plan")
        self.assertEqual(review["scope"]["assets"]["bytes"], 17 << 20)
        result = cli("run", "--scope", review["scopeSha256"])
        self.assertEqual([x["state"] for x in result["receipt"]["steps"]], ["passed", "passed"])
        with test.host._lock():
            verified = runner.verified(test.host, job.ticket)
        self.assertEqual(verified["assetsSha256"], review["scope"]["assets"]["manifestSha256"])
        next_job = replace(job, ticket=test.next_gate(2))
        self.assertEqual(test.plan(next_job)["scope"]["reuse"]["ticket"], job.ticket)
        self.assertIsNone(test.plan(replace(next_job, assets=None))["scope"]["reuse"])
        with self.item.open("r+b") as data:
            data.write(b"!")
        self.assertIsNone(test.plan(next_job)["scope"]["reuse"])

    @fixtures.isolated
    def test_build_cache_and_stale_review_bind_asset_pack(self):
        test = self.case
        test.spec["buildCacheSeconds"] = 3600
        test.save()
        self.assertEqual(test.execute(self.job)["receipt"]["verdict"], "pass")
        next_job = replace(self.job, ticket=test.next_gate(2))
        previous = test.plan(next_job)
        self.assertEqual(previous["scope"]["buildReuse"]["ticket"], self.job.ticket)
        self.item.write_bytes(b"replacement!!")
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            test.execute(next_job, previous)
        self.assertIsNone(test.plan(next_job)["scope"]["buildReuse"])
        current = test.plan(next_job)
        with self.assertRaisesRegex(ReviewError, "changed_assets"):
            runner.run(test.host, next_job, current["scopeSha256"],
                       authorize=lambda: self.item.write_bytes(b"changed again"))
        self.assertEqual(runner.status(test.root, next_job.ticket), {"status": "missing"})

    @fixtures.isolated
    def test_change_during_last_suite_keeps_original_ticket_unconfirmed(self):
        test = self.case
        call = runner.sandbox.execute

        def replace_host_bytes(platform, source=None, step=None, artifact=None, **options):
            if artifact:
                self.item.write_bytes(b"changed")
            return call(platform, source, step, artifact, **options)

        with patch.object(runner.sandbox, "execute", side_effect=replace_host_bytes):
            with self.assertRaisesRegex(ReviewError, "changed_assets"):
                test.execute(self.job)
        self.assertEqual(runner.status(test.root, test.ticket)["status"], "unconfirmed")
        self.assertFalse(test.host._has("notifications"))
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            test.execute(self.job)
