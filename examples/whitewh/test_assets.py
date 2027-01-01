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


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class SharedGame(unittest.TestCase):
    def setUp(self):
        test = self.case = fixtures.Runner()
        self.addCleanup(test.doCleanups)
        test.setUp()
        self.file = test.root.parent / "working-set.json"
        self.path = "Content/Maps/hangar.umap"
        self.map = test.repo / self.path
        self.map.parent.mkdir(parents=True)
        self.map.write_bytes(b"latest level")
        self.sources = ["src/", "other/", "pack.py", "check.py"]
        self.selection = dict(format="whitewh.working-set/1", sources=self.sources, assets=[self.path])
        self.save(self.selection)
        test.spec["suites"][0]["paths"].append("Content/Maps/")
        test.save()
        self.job = replace(test.job, assets=self.file, base=test.head)

    def save(self, data):
        self.file.write_bytes(runner.canonical(data))
        self.file.chmod(0o600)

    def test_only_named_paths_enter_the_sealed_pack_and_identity(self):
        def review():
            with patch.object(os, "scandir", side_effect=AssertionError("no directory enumeration")):
                return assets.review(self.job, self.case.root)[0]

        reviewed = review()
        self.assertEqual(reviewed["files"], [dict(path=self.path, bytes=12,
            sha256=hashlib.sha256(b"latest level").hexdigest())])
        (self.map.parent / "unrelated").write_bytes(b"other member's edits")
        self.assertEqual(reviewed, review())
        with ExitStack() as stack:
            sealed, descriptors = assets.review(self.job, self.case.root, stack)
            self.assertEqual(sealed, reviewed)
            self.assertEqual(list(descriptors), [self.path])
            self.map.write_bytes(b"replacement!")
            self.assertEqual(os.pread(descriptors[self.path], 20, 0), b"latest level")
            with self.assertRaisesRegex(ReviewError, "changed_assets"):
                assets.check(self.file, sealed, self.job.repo)

    def test_refuse_ambiguous_malformed_or_unsafe_selections(self):
        for invalid in (dict(assets=[]), dict(assets=[self.path] * 2), dict(assets=["../escape"]),
                        dict(assets=[".git/config"]), dict(assets=["src/input.txt"]),
                        dict(sources=["Content/"]), dict(sources=["src/", "src/input.txt"]),
                        dict(sources=["../tests/"]), dict(sources=["*.py"]), dict(sources=["SRC/", "src/"]),
                        dict(sources=["f" + str(i) for i in range(33)]), dict(repo="/other")):
            self.save(dict(self.selection, **invalid))
            with self.subTest(invalid=invalid), self.assertRaises(ReviewError):
                assets.review(self.job, self.case.root)
        self.save(self.selection)
        self.file.chmod(0o644)
        with self.assertRaisesRegex(ReviewError, "private_selection"):
            assets.review(self.job, self.case.root)
        self.file.chmod(0o600)
        (self.map.parent / ".git").touch()
        with self.assertRaisesRegex(ReviewError, "nested_checkout"):
            assets.review(self.job, self.case.root)
        (self.map.parent / ".git").unlink()
        hidden = self.map.parent.with_name("hidden")
        self.map.parent.rename(hidden)
        self.map.parent.symlink_to(hidden)
        with self.assertRaises(ReviewError):
            assets.review(self.job, self.case.root)

    def test_refuse_full_offload_uncovered_or_incomplete_sources(self):
        with self.assertRaisesRegex(ReviewError, "affected_build_required"):
            self.case.plan(replace(self.job, full=True, base=None))
        with self.assertRaisesRegex(ReviewError, "local_working_set_only"):
            runner._inputs(self.job, self.case.root, remote=True)
        self.save(dict(self.selection, sources=["absent/"]))
        with self.assertRaisesRegex(ReviewError, "empty_source|incomplete_source_selection"):
            self.case.plan(self.job)
        self.save(dict(self.selection, sources=["src/"]))
        with self.assertRaisesRegex(ReviewError, "change_outside"):
            self.case.plan(replace(self.job, base=self.case.job.base))
        self.save(self.selection)
        self.case.spec["suites"][0]["paths"].remove("Content/Maps/")
        self.case.save()
        with self.assertRaisesRegex(ReviewError, "unmapped_change"):
            self.case.plan(self.job)

    @fixtures.isolated
    def test_shared_game_uses_only_selected_inputs_beside_300_gib_of_content(self):
        test = self.case
        game = test.repo / "Hangar.uproject"
        game.write_text("{}")
        self.sources.append(game.name)
        self.save(self.selection)
        large = test.repo / "Content/unrelated.uasset"
        with large.open("wb") as stream:
            stream.truncate(17 << 20)  # A tracked Git blob above the ordinary per-file cap.
        check = b"""
from pathlib import Path
assert Path('Hangar.uproject').is_file()
assert not Path('sum.c').exists()
assert not Path('Content').exists()
assert not Path('/assets/Content/unrelated.uasset').exists()
room = Path('/assets/Content/Maps/hangar.umap')
assert room.read_bytes() == b'finished level'
try:
    room.write_bytes(b'unapproved')
except OSError:
    pass
else:
    raise AssertionError('writable asset')
"""
        (test.repo / "check.py").write_bytes(check + fixtures.CHECK)
        test.commit()
        # The real build must neither enumerate nor copy this unrelated working file.
        with large.open("wb") as stream:
            stream.truncate(300 << 30)
        before = large.stat()
        (test.repo / "other/half.txt").write_text("unfinished edit by another worker")
        (test.repo / "pack.py").write_bytes(check + fixtures.PACK)
        self.map.write_bytes(b"finished level")
        job = replace(self.job, head=test.head, base=test.head, files=("pack.py",))
        with self.assertRaisesRegex(ReviewError, "source_limit"):
            test.plan(replace(job, assets=None))
        review = test.plan(job)
        scope = review["scope"]
        self.assertEqual(scope["source"]["paths"], self.sources)
        self.assertEqual(scope["source"]["files"], 5)
        self.assertLess(scope["source"]["sourceBytes"], 8192)
        self.assertEqual(scope["source"]["workingSetSha256"], scope["assets"]["workingSetSha256"])
        self.assertEqual((scope["assets"]["bytes"], scope["changed"], scope["full"]), (14, 2, False))
        self.assertNotIn(str(test.repo), json.dumps(scope))
        result = test.execute(job, review)
        self.assertEqual([x["state"] for x in result["receipt"]["steps"]], ["passed", "passed"])
        self.assertEqual(result["status"], "applied")
        after = large.stat()
        self.assertEqual((after.st_size, after.st_blocks, after.st_mtime_ns, after.st_atime_ns),
                         (300 << 30, before.st_blocks, before.st_mtime_ns, before.st_atime_ns))
        self.assertEqual((test.repo / "other/half.txt").read_text(), "unfinished edit by another worker")
        with test.host._lock():
            self.assertFalse(runner.verified(test.host, job.ticket)["full"])

    @fixtures.isolated
    def test_asset_only_change_selects_suite_and_invalidates_cached_pass(self):
        test = self.case
        test.spec["cacheSeconds"] = 3600
        test.save()
        first = test.plan(self.job)
        self.assertEqual(first["scope"]["changed"], 1)
        self.assertEqual(test.execute(self.job, first)["receipt"]["verdict"], "pass")
        other = replace(self.job, ticket=test.next_gate(2))
        proposal = test.plan(other)
        self.assertEqual(proposal["scope"]["reuse"]["ticket"], self.job.ticket)
        self.map.write_bytes(b"updated data")
        self.assertIsNone(test.plan(other)["scope"]["reuse"])
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            test.execute(other, proposal)
        latest = test.plan(other)
        self.save(dict(self.selection, sources=[*self.sources, "sum.c"]))
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            test.execute(other, latest)
        self.assertIsNone(test.plan(other)["scope"]["reuse"])
