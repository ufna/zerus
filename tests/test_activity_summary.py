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
EXAMPLES = REPO / "client/src/extensions/examples"
GROUPS = (EXAMPLES / "activity-groups.json").read_text(encoding="utf-8")
BREAKDOWN = (EXAMPLES / "activity.json").read_text(encoding="utf-8")
# Canonical manifest fingerprints from the offline extension-contract fixtures.
GROUPS_DIGEST = "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6"
BREAKDOWN_DIGEST = "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c"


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

    def start_worker(self, name, *, package_json=None):
        request = dict(schema=1, name=name, max_pages=64)
        if package_json is not None:
            request.update(schema=2, package_json=package_json)
        worker = subprocess.Popen([str(HGS), *ARGS, "--job", "start"], cwd=self.root, env=self.env,
                                  text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)

        def finish():
            if worker.poll() is None:
                worker.kill()
            worker.communicate(timeout=10)

        self.addCleanup(finish)
        worker.stdin.write(json.dumps(request))
        worker.stdin.close()
        worker.stdin = None
        end = time.monotonic() + 5
        while worker.poll() is None and time.monotonic() < end:
            if package_json is None:
                status = self.job("inspect")
            else:
                reply = self.invoke([*ARGS, "--job", "inspect"], {"schema": 2})
                self.assertEqual(reply.returncode, 0, reply.stderr)
                status = json.loads(reply.stdout)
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

    def projection(self, record, verb=None, *, reject=False, **fields):
        args = ARGS if verb is None else [*ARGS, "--job", verb]
        reply = self.invoke(args, dict(schema=2, **fields))
        for secret in (record["name"], record["session_id"], record["conversation_id"],
                       record["run_id"], "private text", "private-kind"):
            self.assertNotIn(secret, reply.stdout + reply.stderr)
        if reject:
            self.assertNotEqual(reply.returncode, 0)
            self.assertFalse(reply.stdout)
            return
        self.assertEqual(reply.returncode, 0, reply.stderr)
        result = json.loads(reply.stdout)
        self.assertEqual(result["schema"], 2)
        self.assertEqual(result["scope"], "retained_activity")
        for key in ("counts", "by_kind", "events", "payload", "package_json", "permissions"):
            self.assertNotIn(key, result)
        for raw in ("PostToolUse", "UserPromptSubmit", "studio.groups", "studio.activity"):
            self.assertNotIn(raw, reply.stdout)
        if verb:
            self.assertNotIn("checkpoint", result)
        if "package_json" not in fields:
            for key in ("groups", "ungrouped", "breakdown"):
                self.assertNotIn(key, result)
        return result

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_projected_pages_bind_the_manifest_and_keep_only_the_selected_timeline(self):
        record, binding, journal = self.fixture(128)
        record["cleared_conversations"] = ["before"]
        binding.write_text(json.dumps(record))
        name, conversation = record["name"], record["conversation_id"]
        tail = [
            {"type": "UserPromptSubmit", "run_id": "earlier-run", "detail": "private text"},
            {"type": "AgentMessage"},
            {"type": "Stop", "source": "claude_transcript", "detail": "private text"},
            {"type": "Stop"},
            {"type": "Stop", "agent_id": "child", "detail": "private text"},
            {"type": "Stop", "origin": "peer_message", "detail": "private text"},
            {"type": "PreToolUse"}, {"type": "PostToolUseFailure"}, {"type": "StopFailure"},
            {"type": "private-kind"},
            {"type": "AgentMessage", "inherited_from": "parent"},
            {"type": "UserPromptSubmit", "inherited_from": None},
            {"type": "Inherited"},
        ]
        with closing(sqlite3.connect(journal)) as db:
            db.executemany("INSERT INTO events(name,conversation,payload) VALUES(?,?,?)", [
                (name, "before" if i == 0 else conversation, json.dumps(event))
                for i, event in enumerate(tail)
            ] + [
                (name, conversation, "bad"),
                (name, "unrelated", json.dumps({"type": "PreToolUse"})),
                ("another", conversation, json.dumps({"type": "AgentMessage"})),
            ])
            db.execute("INSERT INTO events(name,conversation,payload) VALUES(?,?,zeroblob(1048577))",
                       (name, conversation))
            db.commit()
        original = journal.read_bytes()
        selection = dict(name=name, session_id=record["session_id"])
        first = self.projection(record, **selection, package_json=GROUPS)
        self.assertEqual(first["package_digest"], GROUPS_DIGEST)
        self.assertEqual(first["groups"], {"messages": 0, "tools": 128, "errors": 0})
        self.assertEqual((first["rows"], first["ungrouped"], first["excluded"]), (128, 0, 0))
        self.assertFalse(first["partial"])
        self.assertNotIn("breakdown", first)
        checkpoint = first["checkpoint"]
        legacy = self.invoke(ARGS, dict(schema=1, **selection, checkpoint=checkpoint))
        self.assertNotEqual(legacy.returncode, 0)
        self.assertFalse(legacy.stdout)
        for other in (BREAKDOWN, GROUPS.replace('"bars"', '"counts"')):
            self.projection(record, **selection, checkpoint=checkpoint, package_json=other, reject=True)
        # Equivalent formatting survives the process boundary. Edits do not.
        same = json.dumps(json.loads(GROUPS), sort_keys=True)
        last = self.projection(record, **selection, checkpoint=checkpoint, package_json=same)
        self.assertEqual(last["package_digest"], GROUPS_DIGEST)
        self.assertEqual(last["groups"], {"messages": 3, "tools": 1, "errors": 2})
        self.assertEqual(last["ungrouped"], 4)
        page = self.projection(record, **selection, package_json=BREAKDOWN)
        self.assertEqual(page["breakdown"], {"prompts": 0, "replies": 0, "tools": 128, "other": 0})
        totals = self.projection(record, **selection, checkpoint=page["checkpoint"], package_json=BREAKDOWN)
        self.assertEqual(totals["package_digest"], BREAKDOWN_DIGEST)
        self.assertEqual(totals["breakdown"], {"prompts": 1, "replies": 2, "tools": 2, "other": 5})
        self.assertNotIn("groups", totals)
        self.assertNotIn("ungrouped", totals)
        for result in (last, totals):
            self.assertIsNone(result["checkpoint"])
            self.assertEqual((result["rows"], result["excluded"]), (15, 3))
            self.assertEqual((result["malformed"], result["oversized"]), (1, 1))
            self.assertTrue(result["partial"])
        self.assertEqual(journal.read_bytes(), original)
        self.assertFalse((self.state / "activity-summary-v1").exists())
        self.assertFalse((self.state / "analytics").exists())

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_only_transient_package_reads_signal_retry_without_losing_the_prefix(self):
        record, _, journal = self.fixture()
        request = dict(schema=2, name=record["name"], package_json=GROUPS)
        first = json.loads(self.invoke(ARGS, request).stdout)
        request["checkpoint"] = first["checkpoint"]
        with closing(sqlite3.connect(journal)) as db:
            db.execute("BEGIN EXCLUSIVE")
            busy = self.invoke(ARGS, request)
            self.assertEqual((busy.returncode, busy.stdout), (75, ""))
            self.assertEqual(self.invoke(ARGS, dict(schema=1, name=record["name"])).returncode, 1)
            db.rollback()
        self.assertEqual(json.loads(self.invoke(ARGS, request).stdout)["rows"], 2)
        request["checkpoint"]["stamp"] = "0" * 64
        self.assertEqual(self.invoke(ARGS, request).returncode, 1)

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_projected_pages_pin_the_current_run_and_bound_each_request(self):
        record, _, _ = self.fixture(385)
        pins = {k: record[k] for k in ("session_id", "run_id", "conversation_id")}
        request = dict(name=record["name"], package_json=GROUPS, **pins)
        for key in pins:
            incomplete = {k: v for k, v in request.items() if k != key}
            self.projection(record, **incomplete, reject=True)
        for key in ("run_id", "conversation_id"):
            self.projection(record, **{**request, key: "stale"}, reject=True)
        for limit in (0, 9):
            self.projection(record, **request, max_pages=limit, reject=True)
        for fields in (pins, {"max_pages": 1}):
            legacy = self.invoke(ARGS, dict(schema=1, name=record["name"], **fields))
            self.assertNotEqual(legacy.returncode, 0)
            self.assertFalse(legacy.stdout)
        self.projection(record, "start", **request, reject=True)

        page = self.projection(record, **request)
        self.assertEqual(page["rows"], 128)
        rows = page["rows"]
        # A cooperative yield can shorten a batch. Resume its exact checkpoint.
        for limit in (2, 8, 1):
            if page["checkpoint"] is None:
                break
            page = self.projection(record, **request, checkpoint=page["checkpoint"], max_pages=limit)
            self.assertGreater(page["rows"], 0)
            self.assertLessEqual(page["rows"], limit * 128)
            self.assertEqual(page["groups"], {"messages": 0, "tools": page["rows"], "errors": 0})
            rows += page["rows"]
        self.assertIsNone(page["checkpoint"])
        self.assertEqual(rows, 385)
        self.assertFalse((self.state / "activity-summary-v1").exists())

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_projection_jobs_keep_separate_reports_and_require_the_same_package_for_counts(self):
        record, _, journal = self.fixture()
        name = record["name"]
        legacy = self.job("start", name=name, max_pages=1)
        self.assertEqual(self.projection(record, "inspect")["status"], "idle")
        first = self.projection(record, "start", name=name, package_json=GROUPS, max_pages=1)
        self.assertEqual((first["status"], first["reason"], first["rows"]), ("paused", "budget", 128))
        self.assertEqual(first["groups"], {"messages": 0, "tools": 128, "errors": 0})
        job_id = first["job_id"]
        self.assertNotEqual(job_id, legacy["job_id"])
        progress = self.projection(record, "inspect")
        self.assertEqual(progress["package_digest"], GROUPS_DIGEST)
        self.assertEqual((progress["job_id"], progress["rows"]), (job_id, 128))
        # A budget pause is already durable. No timing race with a live worker.
        self.assertEqual(self.projection(record, "pause", job_id=job_id), progress)
        self.projection(record, "pause", job_id=job_id, package_json=GROUPS, reject=True)
        self.projection(record, "pause", job_id=legacy["job_id"], reject=True)
        self.refused("resume", name=name, job_id=job_id)
        self.projection(record, "resume", name=name, job_id=job_id, reject=True)
        for other in (GROUPS.replace('"bars"', '"counts"'), BREAKDOWN):
            self.projection(record, "inspect", package_json=other, reject=True)
            self.projection(record, "resume", name=name, job_id=job_id, package_json=other, reject=True)
        self.assertEqual(self.projection(record, "inspect", package_json=GROUPS), first)
        self.assertEqual(self.job("inspect"), legacy)
        with closing(sqlite3.connect(journal)) as db:
            db.execute("INSERT INTO events(name,conversation,payload) SELECT name,conversation,payload "
                       "FROM events WHERE seq=1")
            db.commit()
        done = self.projection(record, "resume", name=name, job_id=job_id,
                               package_json=json.dumps(json.loads(GROUPS)))
        self.assertEqual((done["status"], done["pages"], done["rows"]), ("complete", 2, 130))
        self.assertEqual(done["groups"], {"messages": 0, "tools": 130, "errors": 0})
        self.assertEqual(done["ungrouped"], 0)
        self.assertEqual(self.projection(record, "inspect", package_json=GROUPS), done)
        self.assertEqual(self.projection(record, "inspect")["rows"], 130)
        self.assertEqual(self.job("resume", name=name, job_id=legacy["job_id"])["counts"], {"PostToolUse": 130})
        for path in (self.state / "activity-summary-v1").iterdir():
            self.assertEqual(path.stat().st_mode & 0o077, 0)
            data = path.read_bytes()
            for secret in (b"private", record["session_id"].encode(), b"studio.groups", b"package_json"):
                self.assertNotIn(secret, data)
        self.assertFalse(list(self.root.rglob("extension-packages*.json")))
        self.assertFalse(list(self.root.rglob("settings.json")))
        self.assertFalse((self.state / "analytics").exists())

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_legacy_worker_lease_does_not_revive_an_interrupted_projection(self):
        import fcntl

        record, _, _ = self.fixture(7000)
        name = record["name"]
        worker, job_id = self.start_worker(name, package_json=GROUPS)
        worker.kill()
        worker.communicate(timeout=10)
        request = dict(name=name, job_id=job_id, package_json=GROUPS, max_pages=1)
        # A legacy worker holds this lease alone. Keep it until all three
        # commands return, without racing a second process's page budget.
        with (self.state / "activity-summary-v1" / "worker.lock").open("r+b") as lease:
            fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
            paused = self.projection(record, "inspect")
            self.assertEqual((paused["status"], paused["reason"]), ("paused", "interrupted"))
            self.assertEqual(paused["job_id"], job_id)
            self.assertEqual(self.projection(record, "pause", job_id=job_id), paused)
            self.projection(record, "resume", **request, reject=True)
        step = self.projection(record, "resume", **request)
        self.assertEqual(step["rows"], paused["rows"] + 128)
        self.assertEqual(step["groups"]["tools"], step["rows"])

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_retention_loss_invalidates_the_projection_and_discards_saved_totals(self):
        record, _, journal = self.fixture()
        request = dict(name=record["name"], package_json=BREAKDOWN)
        page = self.projection(record, **request)
        first = self.projection(record, "start", **request, max_pages=1)
        self.assertEqual(first["breakdown"], page["breakdown"])
        with closing(sqlite3.connect(journal)) as db:
            db.execute("DELETE FROM events WHERE seq=129")
            db.commit()
        self.projection(record, **request, checkpoint=page["checkpoint"], reject=True)
        invalid = self.projection(record, "resume", **request, job_id=first["job_id"])
        self.assertEqual((invalid["status"], invalid["reason"]), ("invalid", "retention_gap"))
        self.assertEqual((invalid["rows"], invalid["pages"]), (0, 0))
        self.assertEqual(invalid["breakdown"], {"prompts": 0, "replies": 0, "tools": 0, "other": 0})
        self.assertEqual(self.projection(record, "inspect")["status"], "invalid")
        self.projection(record, "resume", **request, job_id=first["job_id"], reject=True)
        restart = self.projection(record, "start", **request, max_pages=1)
        self.assertNotEqual(restart["job_id"], first["job_id"])
        done = self.projection(record, "resume", **request, job_id=restart["job_id"])
        self.assertEqual(done["status"], "complete")
        self.assertEqual(done["breakdown"], {"prompts": 0, "replies": 0, "tools": 129, "other": 0})

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_projection_accepts_only_explicit_activity_package_text(self):
        record, _, _ = self.fixture(1)
        name = record["name"]
        self.projection(record, name=name, reject=True)
        self.projection(record, "start", name=name, reject=True)
        self.refused("start", name=name, package_json=GROUPS)
        self.projection(record, name=name, package_json=GROUPS, enable=True, reject=True)
        for package in [
            json.loads(GROUPS), "studio.groups", " " * 4096 + GROUPS,
            (EXAMPLES / "inspector.json").read_text(encoding="utf-8"),
            GROUPS.replace('{', '{"schema":1,', 1),
            GROUPS.replace("activity.groups.render/1", "activity.breakdown.render/1"),
        ]:
            self.projection(record, name=name, package_json=package, reject=True)
        self.assertFalse((self.state / "activity-summary-v1").exists())
        self.assertFalse((self.state / "analytics").exists())


if __name__ == "__main__":
    unittest.main()
