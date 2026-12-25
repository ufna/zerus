"""Owner-only Activity summaries against a private synthetic journal."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import unittest
import uuid

REPO = Path(__file__).resolve().parents[1]
HGS = Path(os.environ.get("HGS_TEST_BIN", REPO / "target/debug/hgs")).resolve()
ARGS = ["analytics", "--json", "--activity-summary"]


class ActivitySummary(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="zerus-activity-summary-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.state = self.root / "state"
        self.state.mkdir(mode=0o700)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("HGS_", "ZERUS_CLIENT_"))}
        self.env.update(HOME=str(self.root), USERPROFILE=str(self.root),
                        HGS_STATE_DIR=str(self.state), HGS_CONFIG_DIR=str(self.root / "config"),
                        HGS_SELF="fixture", HGS_PEERS="")

    def invoke(self, args, request):
        return subprocess.run([str(HGS), *args], input=json.dumps(request), text=True, timeout=10,
                              cwd=self.root, env=self.env, capture_output=True)

    def test_local_only_without_remote_or_read_only_analytics_routes(self):
        # A guarded call does not support dry-run. No transport binary is on
        # this private path if the early forwarding check ever regresses.
        self.env["PATH"] = str(self.root)
        for args in [
            ["--dry-run", "@remote.invalid", *ARGS],
            ["@remote.invalid", "--expect-machine", str(uuid.uuid4()), *ARGS],
            ["--client", "peer", *ARGS],
            ["--dry-run", "@remote.invalid", *ARGS, "--job", "start"],
            ["--client", "peer", *ARGS, "--job", "inspect"],
        ]:
            with self.subTest(args=args):
                result = self.invoke(args, {})
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Activity summaries are local only", result.stderr)
                self.assertFalse(result.stdout)
        self.assertNotEqual(self.invoke([*ARGS, "--read-only"], {}).returncode, 0)
        self.assertNotEqual(self.invoke([*ARGS, "--job", "start", "--read-only"], {}).returncode, 0)
        self.assertNotEqual(self.invoke(ARGS, {"schema": 1, "name": "missing", "unknown": 1}).returncode, 0)
        self.assertFalse((self.state / "events.sqlite3").exists())
        self.assertFalse((self.state / "analytics").exists())
        self.assertFalse((self.state / "activity-summary-v1").exists())

    def fixture(self, rows=130):
        name = "codex/example/private"
        record = dict(version=1, name=name, agent="codex", session_id=str(uuid.uuid4()),
                      conversation_id="private-conversation", run_id="private-run")
        binding = self.state / (hashlib.sha256(name.encode()).hexdigest() + ".json")
        binding.write_text(json.dumps(record))
        journal = self.state / "events.sqlite3"
        with closing(sqlite3.connect(journal)) as db:
            db.executescript("CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);"
                             "CREATE INDEX events_session ON events(name,conversation,seq);")
            db.executemany("INSERT INTO events VALUES(?,?,?,?)", [
                (i, name, record["conversation_id"], json.dumps({"type": "PostToolUse", "detail": "private text"}))
                for i in range(1, rows + 1)
            ])
            db.commit()
        return record, binding, journal

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_page_resume_across_processes_without_collecting_or_revealing_messages(self):
        record, binding, journal = self.fixture()
        original = journal.read_bytes()
        request = dict(schema=1, name=record["name"])
        first = self.invoke(ARGS, request)
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertNotIn("private", first.stdout)
        self.assertNotIn(record["session_id"], first.stdout)
        result = json.loads(first.stdout)
        self.assertEqual(result["counts"], {"PostToolUse": 128})
        request["checkpoint"] = result["checkpoint"]
        last = self.invoke(ARGS, request)
        self.assertEqual(last.returncode, 0, last.stderr)
        self.assertEqual(json.loads(last.stdout)["counts"], {"PostToolUse": 2})
        self.assertIsNone(json.loads(last.stdout)["checkpoint"])
        binding.write_text(json.dumps({**record, "run_id": "replacement"}))
        stale = self.invoke(ARGS, request)
        self.assertNotEqual(stale.returncode, 0)
        self.assertIn("Discard accumulated counts", stale.stderr)
        self.assertFalse(stale.stdout)
        self.assertEqual(journal.read_bytes(), original)
        self.assertFalse((self.state / "analytics").exists())
        self.assertFalse((self.state / "activity-summary-v1").exists())

    def job(self, verb, **fields):
        reply = self.invoke([*ARGS, "--job", verb], dict(schema=1, **fields))
        self.assertEqual(reply.returncode, 0, reply.stderr)
        self.assertNotIn("private", reply.stdout)
        self.assertNotIn("checkpoint", reply.stdout)
        return json.loads(reply.stdout)

    def refused(self, verb, **fields):
        reply = self.invoke([*ARGS, "--job", verb], dict(schema=1, **fields))
        self.assertNotEqual(reply.returncode, 0)
        self.assertFalse(reply.stdout)
        self.assertNotIn("private text", reply.stderr)

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_bounded_private_job_and_fenced_replacement(self):
        record, _, journal = self.fixture()
        name = record["name"]
        folder = self.state / "activity-summary-v1"
        self.assertEqual(self.job("inspect")["status"], "idle")
        for operation, fields in [
            ("start", dict(name=name, max_pages=0)), ("start", dict(name=name, max_pages=65)),
            ("inspect", dict(name=name)), ("pause", {}), ("resume", dict(name=name)),
            ("start", dict(name=name, checkpoint={})), ("stop", {}),
        ]:
            self.refused(operation, **fields)
        self.assertFalse(folder.exists())
        with closing(sqlite3.connect(journal)) as db:
            db.execute("UPDATE events SET payload = 'bad' WHERE seq = 2")
            db.commit()
        first = self.job("start", name=name, max_pages=1)
        self.assertEqual((first["status"], first["reason"], first["rows"]), ("paused", "budget", 128))
        self.assertTrue(first["partial"])
        self.assertEqual(first, self.job("inspect"))
        self.assertEqual(folder.stat().st_mode & 0o077, 0)
        self.assertEqual({p.name for p in folder.iterdir()}, {"current.json", "worker.lock", "control.lock"})
        for file in folder.iterdir():
            self.assertEqual(file.stat().st_mode & 0o077, 0)
            self.assertLessEqual(file.stat().st_size, 4096)
            self.assertNotIn(record["session_id"], file.read_text())
            self.assertNotIn("private", file.read_text())
        old = first["job_id"]
        self.refused("start", name=name)
        self.refused("resume", name=name, session_id=record["session_id"], job_id=old)
        self.refused("start", name="absent", job_id=old)
        self.assertEqual(first, self.job("inspect"))
        replacement = self.job("start", name=name, job_id=old, max_pages=1)
        self.assertNotEqual(old, replacement["job_id"])
        self.refused("pause", job_id=old)
        self.refused("resume", name=name, job_id=old)
        result = self.job("resume", name=name, job_id=replacement["job_id"])
        self.assertEqual(result["status"], "complete")
        self.assertEqual(result["counts"], {"PostToolUse": 129})
        self.assertEqual(result["malformed"], 1)
        self.assertTrue(result["partial"])
        self.assertFalse((self.state / "analytics").exists())

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_corrupt_or_redirected_state_is_never_followed_or_replaced(self):
        record, _, _ = self.fixture()
        name = record["name"]
        self.job("start", name=name)
        path = self.state / "activity-summary-v1" / "current.json"
        job = json.loads(path.read_text())
        job["totals"]["rows"] += 1
        for corrupt in ["x" * 4097, json.dumps(job)]:
            path.write_text(corrupt)
            self.refused("inspect")
            self.refused("start", name=name)
            self.assertEqual(path.read_text(), corrupt)
        other = self.root / "other"
        path.rename(other)
        path.symlink_to(other)
        self.refused("inspect")
        self.refused("start", name=name)
        self.assertTrue(path.is_symlink())
        self.assertEqual(other.read_text(), corrupt)

    def start_worker(self, name):
        worker = subprocess.Popen([str(HGS), *ARGS, "--job", "start"], cwd=self.root, env=self.env,
                                  text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)

        def finish():
            if worker.poll() is None:
                worker.kill()
            worker.communicate(timeout=10)

        self.addCleanup(finish)
        worker.stdin.write(json.dumps(dict(schema=1, name=name, max_pages=64)))
        worker.stdin.close()
        worker.stdin = None
        end = time.monotonic() + 5
        while worker.poll() is None and time.monotonic() < end:
            status = self.job("inspect")
            if status["status"] == "running":
                return worker, status["job_id"]
            time.sleep(0.01)
        self.fail("Synthetic worker did not publish its first checkpoint")

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_single_writer_pause_and_explicit_recovery_after_worker_exit(self):
        record, _, _ = self.fixture(7000)
        name = record["name"]
        worker, job_id = self.start_worker(name)
        self.refused("start", name=name, job_id=job_id)
        self.refused("resume", name=name, job_id=job_id)
        request = self.job("pause", job_id=job_id)
        self.assertEqual(request["status"], "pausing")
        out, err = worker.communicate(timeout=10)
        self.assertEqual(worker.returncode, 0, err)
        paused = self.job("inspect")
        self.assertEqual(paused, json.loads(out))
        self.assertEqual(paused["reason"], "requested")
        self.assertEqual(paused["rows"], request["rows"])
        complete = self.job("resume", name=name, job_id=job_id, max_pages=64)
        self.assertEqual(complete["status"], "complete")
        self.assertEqual(complete["counts"], {"PostToolUse": 7000})

        worker, job_id = self.start_worker(name)
        worker.kill()
        worker.communicate(timeout=10)
        paused = self.job("inspect")
        self.assertEqual((paused["status"], paused["reason"]), ("paused", "interrupted"))
        self.assertEqual(paused, self.job("inspect"))
        self.refused("start", name=name)
        stepped = self.job("resume", name=name, job_id=job_id, max_pages=1)
        self.assertEqual(stepped["rows"], paused["rows"] + 128)
        self.assertEqual(stepped["reason"], "budget")


if __name__ == "__main__":
    unittest.main()
