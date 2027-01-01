"""Single-connection worker protocol on private pipes, without SSH or a live operator."""

import io
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import test_worker
import worker
import worker_link as link


def line(value):
    return worker.canonical(value) + b"\n"


def approve(review):
    return line(dict(op="run", scopeSha256=review["scopeSha256"]))


@unittest.skipUnless(sys.platform == "linux", "Linux worker")
class WorkerLink(unittest.TestCase):
    def setUp(self):
        fixture = self.fixture = test_worker.Worker()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.root = fixture.job.root.parent
        kit = self.root / "kit"
        for folder in ("examples/whitewh", "examples/provider-build", "examples/revision-desk",
                       "scripts/extensions/provider_lab"):
            (kit / folder).mkdir(parents=True, mode=0o700)
            for path in (worker.source.CHECKOUT / folder).glob("*.py"):
                if not path.name.startswith("test_"):
                    shutil.copyfile(path, kit / folder / path.name)
        self.script = kit / "examples/whitewh/worker_link.py"
        self.command = [sys.executable, "-IB", self.script]
        self.env = dict(PATH="/usr/bin:/bin", HOME="/nonexistent", LC_ALL="C", FIXTURE_SECRET="private fixture")
        self.path = self.script.with_name("worker-link.json")
        self.configure()

    def configure(self):
        self.request = self.fixture.request
        common = dict(version=1, recipeSha256=self.request["recipeSha256"], slots=1, wait=0)
        if worker._supports_recipe(self.fixture.recipe):
            platform = worker.backend().toolchain([self.fixture.recipe["build"], *self.fixture.recipe["suites"]])
            self.hello = dict(common, version=2, workerSha256=self.request["workerSha256"], platform="linux",
                              runtimeSha256=worker._runtime(), platformSha256=worker._digest(platform),
                              capacity=1, available=1)
        self.config = dict(common, root=str(self.fixture.job.root), recipe=str(self.fixture.job.recipe))
        test_worker.private(self.path, line(self.config))
        self.frame = dict(op="plan", request=self.request, bytes=len(self.fixture.data))
        self.transfer = line(self.frame) + self.fixture.data
        self.lookup = line(dict(op="status", request=self.fixture.key))

    def decode(self, raw):
        value = json.loads(raw)
        self.assertEqual(raw, line(value))
        self.assertLessEqual(len(raw), 32769)
        for private in (str(self.root), "private fixture", "build.py", "check.py", "/usr/bin/", "private output"):
            self.assertNotIn(private.encode(), raw)
        return value

    def exchange(self, raw=b"", *, code=0, startup=True, extra=()):
        reply = subprocess.run([*self.command, *extra], cwd=self.root, env=self.env,
                               input=raw, timeout=15, capture_output=True)
        self.assertEqual((reply.returncode, reply.stderr), (code, link.ERROR if code else b""))
        frames = [self.decode(row) for row in reply.stdout.splitlines(keepends=True)]
        if startup:
            self.assertEqual(frames.pop(0), self.hello)
        return frames

    def open(self):
        child = subprocess.Popen(self.command, cwd=self.root, env=self.env,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

        def finish():
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)
            for pipe in (child.stdin, child.stdout, child.stderr):
                pipe.close()

        self.addCleanup(finish)
        self.assertEqual(self.read(child), self.hello)
        child.stdin.write(self.transfer)
        child.stdin.flush()
        return child, self.read(child)

    def read(self, child):
        self.assertTrue(select.select([child.stdout], [], [], 10)[0])
        return self.decode(child.stdout.readline(32770))

    def test_import_needs_no_policy_and_launch_accepts_no_arguments(self):
        self.path.unlink()
        program = "import sys; sys.path.insert(0,sys.argv[1]); import worker_link"
        result = subprocess.run([sys.executable, "-IB", "-c", program, self.script.parent], cwd=self.root,
                                capture_output=True, timeout=10, env=self.env)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))
        self.assertEqual(self.exchange(code=2, startup=False), [])
        self.configure()
        self.assertEqual(self.exchange(code=2, startup=False, extra=("--root", str(self.root))), [])

    def test_policy_is_private_strict_and_pinned(self):
        for change in (dict(version=True), dict(key="no"), dict(slots=True), dict(wait=-1), dict(slots=2),
                       dict(recipeSha256="0" * 64), dict(root="relative"), dict(recipe=str(self.root / "missing"))):
            test_worker.private(self.path, line(dict(self.config, **change)))
            self.assertEqual(self.exchange(code=2, startup=False), [])
        test_worker.private(self.path, b'{"slots":1,' + line(self.config)[1:])
        self.assertEqual(self.exchange(code=2, startup=False), [])
        self.configure()
        self.path.chmod(0o644)
        self.assertEqual(self.exchange(code=2, startup=False), [])
        self.path.chmod(0o600)
        target = self.root / "policy"
        self.path.rename(target)
        self.path.symlink_to(target)
        self.assertEqual(self.exchange(code=2, startup=False), [])

    def test_local_units_refused_before_worker_greeting(self):
        self.fixture.unit_recipe()
        self.configure()
        self.assertEqual(self.exchange(code=2, startup=False), [])
        self.assertEqual(self.fixture.current(), {"status": "missing"})

    def test_greeting_status_and_malformed_commands(self):
        self.assertEqual(self.exchange(), [])
        self.assertEqual(self.exchange(self.lookup), [{"status": "missing"}])
        for request in (self.lookup[:-1], b" " + self.lookup, self.lookup.replace(b"\n", b"\r\n"),
                        b'{"op":"status",' + self.lookup[1:], b"X" * 4096 + b"\n", b"{}\n", b"\xff\n",
                        line(dict(op="status", request="../private")),
                        line(dict(op="status", request=self.fixture.key, path="/tmp/other")),
                        line(dict(op="run", scopeSha256="0" * 64))):
            self.assertEqual(self.exchange(request, code=2), [])
        marker = self.fixture.job.root / (self.fixture.key + ".admitted")
        test_worker.private(marker, b"interrupted")
        self.assertEqual(self.exchange(self.lookup), [{"status": "unknown"}])
        self.assertEqual(self.exchange(self.transfer, code=2), [])
        self.assertEqual(marker.read_bytes(), b"interrupted")

    def test_unapproved_or_corrupt_transfer_cannot_reach_admission(self):
        for change in (dict(workerSha256="1" * 64), dict(recipeSha256="2" * 64), dict(suites=["unit"]),
                       dict(suites=["docs", "unit"]), dict(expires=1), dict(expires=int(time.time()) + 90000),
                       dict(snapshotSha256="3" * 64), dict(root="/tmp/not-a-worker")):
            frame = dict(self.frame, request=dict(self.request, **change))
            self.assertEqual(self.exchange(line(frame) + self.fixture.data, code=2), [])
        for size in (True, 0, -1, 512, worker.source.MAX_ARCHIVE + 10240):
            self.assertEqual(self.exchange(line(dict(self.frame, bytes=size)), code=2), [])
        self.assertEqual(self.exchange(self.transfer[:-1], code=2), [])
        bad = test_worker.archive([("../outside", b"bad")])
        frame = dict(self.frame, request=dict(self.request, snapshotSha256=test_worker.sha(bad)), bytes=len(bad))
        self.assertEqual(self.exchange(line(frame) + bad, code=2), [])
        self.assertEqual(self.fixture.current(), {"status": "missing"})

    def test_private_bounded_stream_and_cleanup_after_review(self):
        self.fixture.data = test_worker.archive([("large", b"A" * (2**21 + 117))])
        self.fixture.save()
        self.configure()
        incoming, sent = [], []
        original = worker.plan

        class Chunks(io.BytesIO):
            def read(self, count):
                if not 0 < count <= 1 << 20:
                    raise AssertionError("unbounded read")
                return super().read(min(32768, count))

        def checked(job):
            incoming.append(job.request.parent)
            self.assertEqual(job.request.parent, job.snapshot.parent)
            self.assertEqual(job.request.parent.stat().st_mode & 0o777, 0o700)
            for path in (job.request, job.snapshot):
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            return original(job)

        with patch.object(link, "CONFIG", self.path), patch.object(link, "HERE", self.script.parent), \
                patch.object(link, "_emit", sent.append), patch.object(worker, "plan", checked):
            link._exchange(Chunks(self.transfer))
        hello, plan = sent
        self.assertEqual(hello, self.hello)
        self.assertEqual(plan["scope"]["source"]["archiveBytes"], len(self.fixture.data))
        self.assertFalse(incoming[0].exists())
        self.assertEqual(self.fixture.current(), {"status": "missing"})

    def test_no_run_without_exact_approval_and_unchanged_admin_policy(self):
        review, = self.exchange(self.transfer)
        self.assertEqual(review["scopeSha256"], worker._digest(review["scope"]))
        self.assertEqual(review["scope"]["request"], self.request)
        self.assertEqual([s["name"] for s in review["scope"]["steps"]], ["build", "unit", "docs"])
        for change in ("scope", "extra", "policy", "recipe"):
            child, plan = self.open()
            command = dict(op="run", scopeSha256=plan["scopeSha256"])
            if change == "scope":
                command["scopeSha256"] = review["scopeSha256"]
            if change == "extra":
                command["program"] = "other"
            if change == "policy":
                test_worker.private(self.path, line(dict(self.config, wait=7)))
            if change == "recipe":
                test_worker.private(self.fixture.job.recipe, b"changed")
            self.assertEqual(child.communicate(line(command), timeout=15), (b"", link.ERROR))
            self.assertEqual(child.returncode, 2)
            self.assertEqual(self.fixture.current(), {"status": "missing"})
            self.configure()

    def test_reader_times_out_even_with_an_open_pipe(self):
        reader, writer = os.pipe()
        with os.fdopen(reader, "rb") as src, os.fdopen(writer, "wb") as stream:
            stream.write(b"{")
            stream.flush()
            with self.assertRaises(TimeoutError):
                link._line(src, 0.05)

    @test_worker.isolated
    def test_withdrawn_policy_during_real_slot_wait_blocks_admission(self):
        test_worker.private(self.fixture.pool / "capacity", b"2\n")
        self.hello.update(slots=2, wait=8, capacity=2, available=1)
        self.config.update(slots=2, wait=8)
        test_worker.private(self.path, line(self.config))
        with worker.runner.slots(self.fixture.pool):
            child, review = self.open()
            self.assertEqual(review["scope"]["resource"], worker.runner.pool_info(self.fixture.pool, count=2, wait=8))
            child.stdin.write(approve(review))
            child.stdin.flush()
            end = time.monotonic() + 5
            while time.monotonic() < end and not list(self.fixture.pool.glob("wait-*")):
                time.sleep(0.02)
            self.assertTrue(list(self.fixture.pool.glob("wait-*")))
            self.path.unlink()
        self.assertEqual(child.communicate(timeout=15), (b"", link.ERROR))
        self.assertEqual(child.returncode, 2)
        self.assertEqual(self.fixture.current(), {"status": "missing"})

    @test_worker.isolated
    def test_real_sandbox_pass_has_a_single_durable_receipt(self):
        child, review = self.open()
        output, error = child.communicate(approve(review), timeout=20)
        self.assertEqual((child.returncode, error), (0, b""))
        result = self.decode(output)
        witness, = self.exchange(self.lookup)
        self.assertEqual(witness, result)
        proof = worker.verified(result, self.request, witness["evidenceSha256"],
                                worker_scope_sha256=review["scopeSha256"])
        self.assertEqual(proof["verdict"], "pass")
        self.assertEqual(self.exchange(self.transfer, code=2), [])
        self.assertEqual(self.fixture.current(), result)

    @test_worker.isolated
    def test_measured_failure_is_not_a_protocol_error(self):
        self.fixture.recipe["suites"][0]["argv"] = [
            "/usr/bin/python3", "-ISB", "-c", "print('private output'); raise SystemExit(7)"]
        self.fixture.save()
        self.configure()
        child, review = self.open()
        output, error = child.communicate(approve(review), timeout=20)
        self.assertEqual((child.returncode, error), (0, b""))
        result = self.decode(output)
        self.assertEqual(result["receipt"]["verdict"], "fail")
        self.assertEqual(result["receipt"]["steps"][-1]["exit"], 7)
        self.assertEqual(self.exchange(self.lookup), [result])

    @test_worker.isolated
    def test_lost_final_stdout_keeps_original_outcome(self):
        child, review = self.open()
        child.stdout.close()
        child.stdin.write(approve(review))
        child.stdin.close()
        self.assertEqual(child.wait(timeout=20), 2)
        self.assertEqual(child.stderr.read(), link.ERROR)
        witness, = self.exchange(self.lookup)
        self.assertEqual(witness["receipt"]["workerScopeSha256"], review["scopeSha256"])
        self.assertEqual(witness["receipt"]["verdict"], "pass")


if __name__ == "__main__":
    unittest.main()
