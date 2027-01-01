"""Transfer and measure synthetic archives in private directories, without Git or a live operator."""

import copy
from dataclasses import replace
import hashlib
import io
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from unittest.mock import patch

import worker
from worker import ReviewError, canonical


isolated = unittest.skipUnless(os.environ.get("ZERUS_TEST_BWRAP") == "1"
                               and Path("/usr/bin/bwrap").is_file(), "opt in to disposable Bubblewrap tests")


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


BUILD = b"""
from pathlib import Path
import os
assert Path.cwd() == Path('/src')
assert not any(Path(p).exists() for p in ('/proc','/operator','/home','/assets','/artifact','/src/.git'))
assert 'FIXTURE_SECRET' not in os.environ
assert Path('data.txt').read_bytes() == b'fixture'
assert Path('docs/' + 'a' * 110).read_bytes() == b'long'
try:
    Path('data.txt').write_bytes(b'changed')
    raise AssertionError('writable source')
except OSError:
    pass
Path('/tmp/program').write_bytes(b'output')
Path('/tmp/private').write_bytes(b'discard')
"""
CHECK = b"""
from pathlib import Path
assert Path('/artifact').read_bytes() == b'output'
assert not Path('/tmp/private').exists()
assert [item.read_bytes() for item in Path('lib').iterdir()] == [b'unicode']
print('ok')
"""


def archive(entries):
    target = io.BytesIO()
    with tarfile.open(fileobj=target, mode="w:", format=tarfile.PAX_FORMAT) as stream:
        for name, data, *kind in entries:
            info = tarfile.TarInfo(name)
            info.mode = 0o644
            info.size = len(data)
            if kind:
                info.type = kind[0]
                info.linkname = "outside"
            stream.addfile(info, io.BytesIO(data))
    return target.getvalue()


def private(path, data):
    path.write_bytes(data)
    path.chmod(0o600)


@unittest.skipUnless(sys.platform == "linux", "Linux worker")
class Worker(unittest.TestCase):
    def setUp(self):
        area = tempfile.TemporaryDirectory()
        self.addCleanup(area.cleanup)
        place = Path(area.name).resolve()
        root, incoming = place / "worker", place / "incoming"
        self.pool = root / "pool"
        for directory in (root, self.pool, incoming):
            directory.mkdir(mode=0o700)
        private(self.pool / "capacity", b"1\n")
        self.job = worker.Job(root, incoming / "request.json", incoming / "source.tar", place / "recipe.json")
        self.data = archive([("build.py", BUILD), ("check.py", CHECK), ("data.txt", b"fixture"),
                             ("docs/" + "a" * 110, b"long"), ("lib/é", b"unicode")])
        self.recipe = dict(version=1, cacheSeconds=0,
                           build=dict(argv=["/usr/bin/python3", "-ISB", "build.py"], seconds=5, memoryMiB=128,
                                      output="program", sha256=sha(b"output")),
                           suites=[dict(name=name, paths=["data.txt"], seconds=5, memoryMiB=128,
                                        argv=["/usr/bin/python3", "-ISB", "check.py"], stdoutSha256=sha(b"ok\n"))
                                   for name in ("unit", "docs")])
        self.key = secrets.token_hex(16)
        self.request = dict(version=1, request=self.key, workerSha256=worker.identity(root),
                            scopeSha256=sha(b"pinned-controller-scope"),
                            expires=int(time.time()) + 600, suites=["unit", "docs"])
        self.save()

    def save(self):
        private(self.job.recipe, canonical(self.recipe))
        private(self.job.snapshot, self.data)
        self.request.update(recipeSha256=sha(self.job.recipe.read_bytes()), snapshotSha256=sha(self.data))
        private(self.job.request, canonical(self.request))

    def command(self, action, *options):
        args = [sys.executable, "-IB", worker.__file__, action, "--root", str(self.job.root)]
        if action in ("plan", "run"):
            args += ["--request", str(self.job.request), "--snapshot", str(self.job.snapshot),
                     "--recipe", str(self.job.recipe), "--slots", str(self.job.slots), "--wait", str(self.job.wait)]
        return [*args, *options]

    def current(self):
        return worker.status(self.job.root, self.key)

    def test_private_transfer_and_local_policy_only(self):
        review = worker.plan(self.job)
        self.assertEqual(self.current(), {"status": "missing"})
        self.assertEqual(review["scope"]["workerSha256"], worker.identity(self.job.root))
        self.assertEqual(review["scope"]["source"]["files"], 5)
        self.assertNotIn(str(self.job.root.parent), json.dumps(review))
        self.assertFalse(any(self.job.root.glob(self.key + "*")))
        for path in (self.job.request, self.job.snapshot, self.job.recipe):
            path.chmod(0o644)
            with self.assertRaises(ReviewError):
                worker.plan(self.job)
            path.chmod(0o600)
        link = self.job.request.parent / "other.tar"
        link.symlink_to(self.job.snapshot)
        with self.assertRaises(ReviewError):
            worker.plan(replace(self.job, snapshot=link))
        link.unlink()
        os.link(self.job.snapshot, link)
        with self.assertRaises(ReviewError):
            worker.plan(self.job)
        link.unlink()
        with self.assertRaisesRegex(ReviewError, "separate_inputs_required"):
            worker.plan(replace(self.job, recipe=self.job.request.parent / "recipe.json"))
        with self.assertRaisesRegex(ReviewError, "invalid_request_id"):
            worker.status(self.job.root, "../invalid")
        self.recipe["cacheSeconds"] = 30
        self.save()
        with self.assertRaisesRegex(ReviewError, "worker_cache_disabled"):
            worker.plan(self.job)

    def unit_recipe(self):
        self.recipe["build"].update(argv=["/usr/bin/cc"], units=dict(
            sources=["main.c", "value.c"], headers=[], cacheSeconds=60))
        self.save()

    def test_local_units_refused_before_worker_admission(self):
        self.unit_recipe()
        with patch.object(worker.sandbox, "toolchain", side_effect=AssertionError), self.assertRaisesRegex(
                ReviewError, "worker_cache_disabled"):
            worker.run(self.job, "f" * 64)
        self.assertEqual(self.current(), {"status": "missing"})

    def test_request_pins_one_worker_before_admission(self):
        other = self.job.root.parent / "other-worker"
        other.mkdir(mode=0o700)
        (other / "pool").mkdir(mode=0o700)
        private(other / "pool/capacity", b"2\n")
        pin = worker.plan(self.job)["scopeSha256"]
        with patch.object(worker.sandbox, "execute", side_effect=AssertionError):
            with self.assertRaisesRegex(ReviewError, "wrong_worker"):
                worker.run(replace(self.job, root=other), pin)
        self.assertEqual(worker.status(other, self.key), {"status": "missing"})
        self.assertEqual(self.current(), {"status": "missing"})

    def test_reject_unsafe_archive_and_noncanonical_members(self):
        for data in (archive([]), archive([("../other", b"x")]), archive([("/escape", b"x")]),
                     archive([(".git/config", b"x")]), archive([("a", b"", tarfile.SYMTYPE)]),
                     archive([("a", b"", tarfile.LNKTYPE)]), archive([("a", b"", tarfile.FIFOTYPE)]),
                     archive([("a", b"one"), ("a", b"two")]), archive([("A", b"x"), ("a", b"y")]),
                     archive([("a", b"x"), ("a/b", b"y")]), self.data[:-512], self.data + bytes(512),
                     self.data[:-1] + b"X", self.data[:257] + b"WRONG" + self.data[262:]):
            self.data = data
            self.save()
            with self.assertRaises(ReviewError):
                worker.plan(self.job)
        self.assertEqual(self.current()["status"], "missing")

    def test_refuse_commands_and_bad_or_stale_requests(self):
        for changes in (dict(argv=["/bin/sh"]), dict(version=True), dict(suites=[]), dict(suites=["docs", "unit"]),
                        dict(suites=["unit", "unit"]), dict(request="bad"), dict(expires=100),
                        dict(expires=int(time.time()) + 90000), dict(recipeSha256="a"*64),
                        dict(snapshotSha256="b"*64), dict(scopeSha256="a"*65)):
            private(self.job.request, canonical(dict(self.request, **changes)))
            with self.subTest(changes=changes), self.assertRaises(ReviewError):
                worker.plan(self.job)
        self.save()
        pin = worker.plan(self.job)["scopeSha256"]
        self.recipe["build"]["seconds"] = 10
        self.save()
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            worker.run(self.job, pin)
        self.recipe["build"]["argv"] = ["/bin/sh", "-c", "anything"]
        self.save()
        with self.assertRaisesRegex(ReviewError, "invalid_command"):
            worker.plan(self.job)
        self.assertEqual(self.current()["status"], "missing")

    @isolated
    def test_cli_measures_exact_transfer_and_recovers_without_replay(self):
        def cli(action, *args):
            return json.loads(subprocess.check_output(self.command(action, *args), timeout=20))

        identity = cli("identity")
        review = cli("plan")
        with patch.dict(os.environ, FIXTURE_SECRET="private"):
            first = cli("run", "--scope", review["scopeSha256"])
        self.assertEqual(first["status"], "measured")
        self.assertEqual(first["receipt"]["workerSha256"], identity["workerSha256"])
        self.assertEqual(first["receipt"]["artifactSha256"], sha(b"output"))
        self.assertEqual([s["name"] for s in first["receipt"]["steps"]], ["build", "unit", "docs"])
        self.assertEqual(first["receipt"]["verdict"], "pass")
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            worker.run(self.job, review["scopeSha256"])
        self.job.snapshot.unlink()
        self.job.request.unlink()
        self.job.recipe.unlink()
        witness = cli("status", "--id", self.key)
        self.assertEqual(witness, first)
        self.assertEqual(worker.verified(first, self.request, witness["evidenceSha256"],
                                       worker_scope_sha256=review["scopeSha256"]), first["receipt"])
        with self.assertRaises(ReviewError):
            worker.verified(first, dict(self.request, scopeSha256="0" * 64), witness["evidenceSha256"])
        for kind in ("missing_step", "failure", "private_data", "artifact", "worker", "extra"):
            changed = copy.deepcopy(first)
            receipt = changed["receipt"]
            if kind == "missing_step":
                receipt["steps"].pop()
            if kind == "failure":
                receipt["steps"][1]["exit"] = 7
            if kind == "private_data":
                receipt["steps"][0]["stderr"] = "output"
            if kind == "artifact":
                receipt["artifactBytes"] = 0
            if kind == "worker":
                receipt["workerSha256"] = "0" * 64
            if kind == "extra":
                receipt["more"] = "fields"
            changed["evidenceSha256"] = sha(canonical(receipt))
            for pin in (witness["evidenceSha256"], changed["evidenceSha256"]):
                with self.assertRaises(ReviewError):
                    worker.verified(changed, self.request, pin)

    @isolated
    def test_real_failure_is_a_redacted_terminal_measurement(self):
        self.recipe["suites"][0].update(retries=1, argv=["/usr/bin/python3", "-ISB", "-c",
            "import sys; print('private output', file=sys.stderr); sys.exit(7)"])
        self.save()
        result = worker.run(self.job, worker.plan(self.job)["scopeSha256"])
        record = worker.verified(result, self.request, self.current()["evidenceSha256"])
        self.assertEqual(record["verdict"], "fail")
        self.assertEqual(len(record["steps"]), 2)
        attempts = record["steps"][1]["attempts"]
        self.assertEqual([attempt["exit"] for attempt in attempts], [7, 7])
        self.assertEqual(attempts[0]["stderrSha256"], sha(b"private output\n"))
        self.assertNotIn("private output", json.dumps(result))
        for path in self.job.root.glob(self.key + "*"):
            self.assertNotIn(b"private output", path.read_bytes())

    @isolated
    def test_unknown_admission_cannot_be_repeated(self):
        pin = worker.plan(self.job)["scopeSha256"]
        with patch.object(worker, "_measure", side_effect=OSError("interrupted")), self.assertRaises(OSError):
            worker.run(self.job, pin)
        self.assertEqual(self.current(), {"status": "unknown"})
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            worker.run(self.job, pin)

    @isolated
    def test_change_during_last_command_cannot_produce_a_receipt(self):
        self.request["suites"] = ["docs"]
        self.save()
        call = worker.sandbox.execute

        def intervene(*args, **kwargs):
            result = call(*args, **kwargs)
            if len(args) > 2 and args[2].get("name") == "docs":
                private(self.job.snapshot, b"changed")
            return result

        pin = worker.plan(self.job)["scopeSha256"]
        with patch.object(worker.sandbox, "execute", side_effect=intervene), self.assertRaisesRegex(
                ReviewError, "changed_inputs"):
            worker.run(self.job, pin)
        self.assertEqual(self.current(), {"status": "unknown"})
        self.assertFalse((self.job.root / (self.key + ".result")).exists())

    @isolated
    def test_racing_processes_cannot_admit_the_same_id_twice(self):
        private(self.pool / "capacity", b"2\n")
        self.job = replace(self.job, wait=5)
        review = worker.plan(self.job)
        args = self.command("run", "--scope", review["scopeSha256"])
        with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as first, \
                subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as second:
            results = [proc.communicate(timeout=20) for proc in (first, second)]
            self.assertEqual(sorted([first.returncode, second.returncode]), [0, 2])
        self.assertEqual([json.loads(err) for out, err in results if err], [{"error": "already_reserved"}])
        self.assertEqual([json.loads(out) for out, err in results if out], [self.current()])

    def test_queue_rechecks_reservation_after_a_real_wait(self):
        with worker.runner.slots(self.pool):
            pin = worker.plan(self.job)["scopeSha256"]
            with self.assertRaisesRegex(ReviewError, "resource_busy"):
                worker.run(self.job, pin)
            self.job = replace(self.job, wait=8)
            pin = worker.plan(self.job)["scopeSha256"]
            child = subprocess.Popen(self.command("run", "--scope", pin), stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE)
            self.addCleanup(child.kill)
            end = time.monotonic() + 5
            while time.monotonic() < end and not list(self.pool.glob("wait-*")):
                time.sleep(0.02)
            self.assertTrue(list(self.pool.glob("wait-*")))
            self.assertEqual(self.current()["status"], "missing")
            private(self.job.snapshot, b"changed")
        out, err = child.communicate(timeout=10)
        self.assertEqual((child.returncode, out), (2, b""))
        self.assertIn("error", json.loads(err))
        self.assertEqual(self.current()["status"], "missing")
