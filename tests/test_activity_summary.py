"""Owner-only Activity summaries against a private synthetic journal."""
from contextlib import ExitStack, closing, contextmanager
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
CLI = "hgs.exe" if os.name == "nt" else "hgs"
HGS = Path(os.environ.get("HGS_TEST_BIN", REPO / "target/debug" / CLI)).resolve()
ARGS = ["analytics", "--json", "--activity-summary"]
EXAMPLES = REPO / "client/src/extensions/examples"
GROUPS = (EXAMPLES / "activity-groups.json").read_text(encoding="utf-8")
BREAKDOWN = (EXAMPLES / "activity.json").read_text(encoding="utf-8")
OUTCOMES = (REPO / "crates/extension-contract/examples/tool-outcomes.json").read_text(encoding="utf-8")
# Canonical manifest fingerprints from the offline extension-contract fixtures.
GROUPS_DIGEST = "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6"
BREAKDOWN_DIGEST = "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c"


@contextmanager
def lock_worker(path):
    """Hold the CLI's nonblocking lease and release it before closing the file."""
    with path.open("r+b") as lease:
        if os.name == "nt":
            import msvcrt
            # fs2's LockFileEx range includes the first byte even on an empty file.
            lease.seek(0)
            msvcrt.locking(lease.fileno(), msvcrt.LK_NBLCK, 1)
            try:
                yield
            finally:
                lease.seek(0)
                msvcrt.locking(lease.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl
            fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
            try:
                yield
            finally:
                fcntl.flock(lease, fcntl.LOCK_UN)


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
        if os.name == "nt":
            self.env.update(APPDATA=str(self.root / "roaming"), LOCALAPPDATA=str(self.root / "local"))

    def assert_private_store(self, folder):
        if os.name != "nt":
            for path in (folder, *folder.iterdir()):
                self.assertEqual(path.stat().st_mode & 0o077, 0)
            return
        # Windows encodes privacy in the owner and access rules. Check both
        # on the actual job directory, its locks and every published report.
        shell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", """
            $ErrorActionPreference = 'Stop'
            $sid = [Security.Principal.SecurityIdentifier]
            $user = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
            $trusted = @($user, 'S-1-5-18', 'S-1-5-32-544', 'S-1-3-4')
            foreach ($path in ($env:STORE_PATHS | ConvertFrom-Json)) {
                $acl = Get-Acl -LiteralPath $path
                if ($acl.GetOwner($sid).Value -ne $user) { throw 'Unexpected report owner' }
                $allow = @($acl.GetAccessRules($true, $true, $sid) | Where-Object {
                    $_.AccessControlType -eq 'Allow' -and
                    -not ($_.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly)
                })
                if (!$allow.Count) { throw 'Missing access rules' }
                foreach ($rule in $allow) {
                    if ($rule.IdentityReference.Value -notin $trusted) { throw 'Unexpected report access' }
                }
            }
        """], env=dict(self.env, STORE_PATHS=json.dumps([str(p) for p in (folder, *folder.iterdir())])),
                       check=True, timeout=15)

    def invoke(self, args, request):
        return subprocess.run([str(HGS), *args], input=json.dumps(request), encoding="utf-8", timeout=10,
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
        if os.name == "nt":
            # Before local opt-in even a valid request cannot read a journal.
            disabled = self.invoke(ARGS, {"schema": 1, "name": "codex/example/private"})
            self.assertNotEqual(disabled.returncode, 0)
            self.assertIn("Local sessions are not enabled", disabled.stderr)
            self.assertFalse(disabled.stdout)
        self.assertFalse((self.state / "events.sqlite3").exists())
        self.assertFalse((self.state / "analytics").exists())
        self.assertFalse((self.state / "activity-summary-v1").exists())

    def fixture(self, rows=130):
        if os.name == "nt":
            # The local journal only needs the opt-in marker. Keep it in the
            # temporary profile without installing or starting a session host.
            config = Path(self.env["HGS_CONFIG_DIR"])
            config.mkdir()
            (config / "local-sessions").touch()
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

    def invoke_job(self, verb, request):
        # A writer may briefly hold the control lock while saving progress.
        # Retry only the explicit pre-admission refusal, never an unknown result.
        for _ in range(3):
            reply = self.invoke([*ARGS, "--job", verb], request)
            if (verb not in ("inspect", "pause") or reply.returncode not in (1, 75)
                    or reply.stdout or reply.stderr != "hgs: Activity summary job is busy\n"):
                break
        return reply

    def job(self, verb, **fields):
        reply = self.invoke_job(verb, dict(schema=1, **fields))
        self.assertEqual(reply.returncode, 0, reply.stderr)
        self.assertNotIn("private", reply.stdout)
        self.assertNotIn("checkpoint", reply.stdout)
        return json.loads(reply.stdout)

    def finish_budgeted(self, previous, resume, *, result=None):
        # A long report may reach the invocation's time limit before its page
        # limit. Only continue a committed budget pause with verified progress.
        for _ in range(8):
            if result is None:
                result = resume(previous)
            self.assertGreater(result["pages"], previous["pages"])
            self.assertGreater(result["rows"], previous["rows"])
            if "job_id" in previous:
                self.assertEqual(result["job_id"], previous["job_id"])
            else:
                self.assertNotEqual(result["token"], previous["token"])
            if result["status"] == "complete":
                self.assertIsNone(result["reason"])
                return result
            self.assertEqual((result["status"], result["reason"]), ("paused", "budget"))
            previous, result = result, None
        self.fail("Report did not complete within eight invocations")

    def refused(self, verb, **fields):
        reply = self.invoke([*ARGS, "--job", verb], dict(schema=1, **fields))
        self.assertNotEqual(reply.returncode, 0)
        self.assertFalse(reply.stdout)
        self.assertNotIn("private text", reply.stderr)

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
        self.assert_private_store(folder)
        self.assertEqual({p.name for p in folder.iterdir()}, {"current.json", "worker.lock", "control.lock"})
        for file in folder.iterdir():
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

    def test_corrupt_or_redirected_state_is_never_followed_or_replaced(self):
        record, _, _ = self.fixture()
        name = record["name"]
        self.job("start", name=name)
        path = self.state / "activity-summary-v1" / "current.json"
        original = path.read_text()
        job = json.loads(original)
        job["totals"]["rows"] += 1
        for corrupt in ["x" * 4097, json.dumps(job)]:
            path.write_text(corrupt)
            self.refused("inspect")
            self.refused("start", name=name)
            self.assertEqual(path.read_text(), corrupt)
        # A redirect to a valid record must be refused even when the JSON
        # alone would pass. Creating a symlink can require a Windows privilege.
        path.write_text(original)
        other = self.root / "other"
        path.rename(other)
        try:
            path.symlink_to(other)
            symlink = True
        except OSError as error:
            if os.name != "nt" or error.winerror != 1314:
                raise
            os.link(other, path)
            symlink = False
        self.refused("inspect")
        self.refused("start", name=name)
        if symlink:
            self.assertTrue(path.is_symlink())
        else:
            self.assertEqual(path.stat().st_nlink, 2)
        self.assertTrue(path.samefile(other))
        self.assertEqual(other.read_text(), original)

    def spawn_worker(self, request, verb="start"):
        worker = subprocess.Popen([str(HGS), *ARGS, "--job", verb], cwd=self.root, env=self.env,
                                  encoding="utf-8", stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)

        def finish():
            if worker.poll() is None:
                worker.kill()
            worker.communicate(timeout=10)

        self.addCleanup(finish)
        worker.stdin.write(json.dumps(request))
        worker.stdin.close()
        worker.stdin = None
        return worker

    def start_worker(self, name, *, package_json=None):
        request = dict(schema=1, name=name, max_pages=64)
        if package_json is not None:
            request.update(schema=2, package_json=package_json)
        worker = self.spawn_worker(request)
        end = time.monotonic() + 5
        while worker.poll() is None and time.monotonic() < end:
            if package_json is None:
                status = self.job("inspect")
            else:
                reply = self.invoke_job("inspect", {"schema": 2})
                self.assertEqual(reply.returncode, 0, reply.stderr)
                status = json.loads(reply.stdout)
            if status["status"] == "running":
                return worker, status["job_id"]
            time.sleep(0.01)
        self.fail("Synthetic worker did not publish its first checkpoint")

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
        self.assertEqual((paused["status"], paused["reason"]), ("paused", "requested"))
        self.assertEqual(paused["rows"], request["rows"])

        def resume(review):
            self.assertEqual(review["job_id"], job_id)
            return self.job("resume", name=name, job_id=job_id, max_pages=64)

        complete = self.finish_budgeted(paused, resume)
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
        request = dict(schema=2, **fields)
        reply = self.invoke(ARGS, request) if verb is None else self.invoke_job(verb, request)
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
        folder = self.state / "activity-summary-v1"
        self.assert_private_store(folder)
        for path in folder.iterdir():
            data = path.read_bytes()
            for secret in (b"private", record["session_id"].encode(), b"studio.groups", b"package_json"):
                self.assertNotIn(secret, data)
        self.assertFalse(list(self.root.rglob("extension-packages*.json")))
        self.assertFalse(list(self.root.rglob("settings.json")))
        self.assertFalse((self.state / "analytics").exists())

    def test_legacy_worker_lease_does_not_revive_an_interrupted_projection(self):
        record, _, _ = self.fixture(7000)
        name = record["name"]
        worker, job_id = self.start_worker(name, package_json=GROUPS)
        worker.kill()
        worker.communicate(timeout=10)
        request = dict(name=name, job_id=job_id, package_json=GROUPS, max_pages=1)
        # A legacy worker holds this lease alone. Keep it until all three
        # commands return, without racing a second process's page budget.
        with lock_worker(self.state / "activity-summary-v1" / "worker.lock"):
            paused = self.projection(record, "inspect")
            self.assertEqual((paused["status"], paused["reason"]), ("paused", "interrupted"))
            self.assertEqual(paused["job_id"], job_id)
            self.assertEqual(self.projection(record, "pause", job_id=job_id), paused)
            self.projection(record, "resume", **request, reject=True)
        step = self.projection(record, "resume", **request)
        self.assertEqual(step["rows"], paused["rows"] + 128)
        self.assertEqual(step["groups"]["tools"], step["rows"])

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

    def test_widget_does_not_expand_or_break_a_retained_projection(self):
        record, _, _ = self.fixture(1)
        widget = json.loads((EXAMPLES / "message-mix-widget.json").read_text(encoding="utf-8"))
        self.projection(record, name=record["name"], package_json=json.dumps(widget), reject=True)
        mixed = json.loads(GROUPS)
        mixed["requires"]["features"] = [
            "session.inspector/1", "session.widget/1", "activity.groups/1", "activity.counts/1"]
        mixed["permissions"] += widget["permissions"]
        mixed["contributes"] += widget["contributes"]
        mixed["contributes"][1]["widget"]["views"] = [
            dict(name=f"View {i}", rows=[dict(label=str(j) + "🌙" * 63, count=["AgentMessage"])
                                        for j in range(4)]) for i in range(4)]
        text = json.dumps(mixed, ensure_ascii=False)
        self.assertGreater(len(text.encode()), 4096)
        result = self.projection(record, name=record["name"], package_json=text)
        self.assertEqual(result["groups"], {"messages": 0, "tools": 1, "errors": 0})
        self.assertNotIn("widget", json.dumps(result))
        self.assertNotEqual(result["package_digest"], GROUPS_DIGEST)

    def test_projection_accepts_only_explicit_activity_package_text(self):
        record, _, _ = self.fixture(1)
        name = record["name"]
        self.projection(record, name=name, reject=True)
        self.projection(record, "start", name=name, reject=True)
        self.refused("start", name=name, package_json=GROUPS)
        self.projection(record, name=name, package_json=GROUPS, enable=True, reject=True)
        for package in [
            json.loads(GROUPS), "studio.groups", " " * 65536 + GROUPS,
            (EXAMPLES / "inspector.json").read_text(encoding="utf-8"),
            GROUPS.replace('{', '{"schema":1,', 1),
            GROUPS.replace("activity.groups.render/1", "activity.breakdown.render/1"),
        ]:
            self.projection(record, name=name, package_json=package, reject=True)
        self.assertFalse((self.state / "activity-summary-v1").exists())
        self.assertFalse((self.state / "analytics").exists())

    @staticmethod
    def view_request(record, package=GROUPS, expected=None):
        view = dict(run_id=record["run_id"], conversation_id=record["conversation_id"])
        if expected is not None:
            view["expected"] = expected
        return dict(schema=2, name=record["name"], session_id=record["session_id"],
                    package_json=package, view=view)

    def view(self, record, verb="inspect", *, package=GROUPS, expected=None, code=0, independent=False):
        request = self.view_request(record, package, expected)
        if independent:
            request["view"]["independent"] = True
        reply = self.invoke_job(verb, request)
        for secret in (record["name"], record["session_id"], record["run_id"], record["conversation_id"],
                       "private text", "PostToolUse", "studio.groups", "studio.activity"):
            self.assertNotIn(secret, reply.stdout + reply.stderr)
        self.assertEqual(reply.returncode, code, reply.stderr)
        if reply.returncode:
            self.assertFalse(reply.stdout)
            return
        result = json.loads(reply.stdout)
        base = dict(schema=2, scope="retained_activity")
        if result["status"] == "idle":
            self.assertEqual(result, dict(base, status="idle", token="idle"))
            return result
        self.assertRegex(result["token"], r"^[a-f0-9]{64}\Z")
        if result["status"] == "other":
            self.assertIsInstance(result["active"], bool)
            self.assertEqual(result, dict(base, status="other", token=result["token"], active=result["active"]))
            return result
        # These fixtures contain only tool events. Check the entire response
        # so an internal job ID or checkpoint cannot reach a desktop report.
        rows = result["rows"]
        counts = (dict(package_digest=GROUPS_DIGEST, groups=dict(messages=0, tools=rows, errors=0), ungrouped=0)
                  if package == GROUPS else
                  dict(package_digest=BREAKDOWN_DIGEST, breakdown=dict(prompts=0, replies=0, tools=rows, other=0)))
        self.assertEqual(result, dict(base, **counts, rows=rows, malformed=0, oversized=0, excluded=0,
                                      partial=False, pages=result["pages"], token=result["token"],
                                      status=result["status"], reason=result["reason"]))
        return result

    def finish_view(self, record, previous, *, package=GROUPS, independent=False, result=None):
        def resume(review):
            return self.view(record, "resume", expected=review["token"],
                             package=package, independent=independent)

        return self.finish_budgeted(previous, resume, result=result)

    def test_only_legacy_jobs_allow_explicit_null_job_id_and_max_pages(self):
        record, _, _ = self.fixture(1)
        for schema in (1, 2):
            request = dict(schema=schema, name=record["name"], job_id=None, max_pages=None)
            if schema == 2:
                request["package_json"] = GROUPS
            reply = self.invoke_job("start", request)
            self.assertEqual(reply.returncode, 0, reply.stderr)
            self.assertEqual(json.loads(reply.stdout)["status"], "complete")
        for key in ("job_id", "max_pages"):
            request = self.view_request(record)
            request[key] = None
            reply = self.invoke_job("inspect", request)
            self.assertEqual((reply.returncode, reply.stdout), (1, ""))

    def test_desktop_view_requires_current_pins_and_explicit_review(self):
        record, binding, _ = self.fixture()
        self.assertEqual(self.view(record)["status"], "idle")
        request = self.view_request(record, expected="idle")
        for view in ([record["run_id"], record["conversation_id"]],
                     dict(request["view"], expected=None)):
            reply = self.invoke_job("inspect", dict(request, view=view))
            self.assertEqual((reply.returncode, reply.stdout), (1, ""))
        for invalid in [
            {k: v for k, v in request.items() if k != "session_id"},
            {k: v for k, v in request.items() if k != "package_json"},
            dict(request, schema=1), dict(request, job_id=str(uuid.uuid4())), dict(request, max_pages=1),
            dict(request, view=[record["run_id"], record["conversation_id"], "idle"]),
            dict(request, view={"run_id": record["run_id"], "expected": "idle"}),
            dict(request, view=dict(request["view"], extra=True)),
        ]:
            reply = self.invoke_job("start", invalid)
            self.assertEqual(reply.returncode, 1)
            self.assertFalse(reply.stdout)
        for verb in ("start", "pause", "resume"):
            self.view(record, verb, code=1)
        for verb in ("inspect", "pause", "resume"):
            self.view(record, verb, expected="idle", code=1)
        for token in ("", "A" * 64, "f" * 63, "g" * 64):
            self.view(record, "start", expected=token, code=1)
        self.view(record, "start", expected="0" * 64, code=76)
        done = self.view(record, "start", expected="idle")
        self.assertEqual((done["status"], done["reason"], done["rows"], done["pages"]), ("complete", None, 130, 2))
        self.assertEqual(done, self.view(record))
        self.view(record, "start", expected="idle", code=76)
        for key in ("run_id", "conversation_id"):
            current = {**record, key: "replacement"}
            binding.write_text(json.dumps(current))
            for verb in ("inspect", "start", "pause", "resume"):
                self.view(record, verb, expected=None if verb == "inspect" else done["token"], code=76)
            other = self.view(current)
            self.assertEqual((other["status"], other["active"]), ("other", False))
            self.view(current, "start", expected=done["token"], code=76)
        binding.write_text(json.dumps(record))
        replacement = self.view(record, "start", expected=done["token"])
        self.assertNotEqual(replacement["token"], done["token"])
        self.view(record, "start", expected=done["token"], code=76)
        self.assertEqual(replacement, self.view(record))

    def test_desktop_replacement_binds_both_the_reviewed_job_and_the_requesting_package(self):
        record, _, _ = self.fixture()
        # Even with matching session and manifest a CLI job has no pinned view.
        legacy = self.projection(record, "start", name=record["name"], session_id=record["session_id"],
                                 package_json=GROUPS, max_pages=1)
        same = self.view(record)
        other = self.view(record, package=BREAKDOWN)
        for report in (same, other):
            self.assertEqual((report["status"], report["active"]), ("other", False))
        for verb in ("pause", "resume"):
            self.view(record, verb, expected=same["token"], code=76)
        self.view(record, "start", package=BREAKDOWN, expected=same["token"], code=76)
        self.assertEqual(self.projection(record, "inspect", package_json=GROUPS), legacy)
        done = self.view(record, "start", package=BREAKDOWN, expected=other["token"])
        self.assertEqual((done["status"], done["rows"]), ("complete", 130))
        self.view(record, "start", expected=same["token"], code=76)
        reviewed = self.view(record)
        self.assertEqual((reviewed["status"], reviewed["active"]), ("other", False))
        self.assertEqual(self.view(record, "start", expected=reviewed["token"])["status"], "complete")

    def test_desktop_budget_pause_replacement_and_stale_resume(self):
        record, _, journal = self.fixture(4100)
        paused = self.view(record, "start", expected="idle")
        self.assertEqual((paused["status"], paused["reason"]), ("paused", "budget"))
        self.assertLessEqual(paused["pages"], 32)
        self.assertEqual(paused["rows"], paused["pages"] * 128)
        self.assertEqual(self.view(record), paused)
        with closing(sqlite3.connect(journal)) as db:
            db.execute("INSERT INTO events(name,conversation,payload) SELECT name,conversation,payload "
                       "FROM events WHERE seq=1")
            db.commit()
        replacement = self.view(record, "start", expected=paused["token"])
        self.assertEqual((replacement["status"], replacement["reason"]), ("paused", "budget"))
        self.view(record, "resume", expected=paused["token"], code=76)
        done = self.finish_view(record, replacement)
        self.assertEqual((done["status"], done["rows"]), ("complete", 4101))
        self.view(record, "start", expected=replacement["token"], code=76)
        self.assertEqual(self.view(record), done)

    def test_outcome_report_exposes_only_eligible_counts_and_coverage_across_pages(self):
        record, _, journal = self.fixture(128)
        with closing(sqlite3.connect(journal)) as db:
            db.executemany("INSERT INTO events(name,conversation,payload) VALUES(?,?,?)", [
                (record["name"], record["conversation_id"], payload)
                for payload in [
                    '{"type":"PostToolUseFailure","detail":"private text"}',
                    '{"type":"PostToolUseFailure","inherited_from":"parent"}',
                    '{"type":"PreToolUse"}',
                    'malformed',
                ]
            ])
            db.commit()
        request = self.view_request(record, package=OUTCOMES, expected="idle")
        request["view"]["independent"] = True
        reply = self.invoke_job("start", request)
        self.assertEqual(reply.returncode, 0, reply.stderr)
        self.assertNotIn("private", reply.stdout)
        result = json.loads(reply.stdout)
        self.assertEqual((result["status"], result["pages"], result["rows"]), ("complete", 2, 132))
        self.assertEqual(result["groups"], {"successes": 128, "failures": 1})
        self.assertEqual((result["ungrouped"], result["excluded"], result["malformed"]), (1, 1, 1))
        self.assertTrue(result["partial"])
        del request["view"]["expected"]
        self.assertEqual(json.loads(self.invoke_job("inspect", request).stdout), result)

    def test_independent_desktop_reports_resume_exact_packages_across_processes(self):
        record, _, _ = self.fixture(4100)
        for package in (GROUPS, BREAKDOWN):
            self.assertEqual(self.view(record, package=package, independent=True)["status"], "idle")
        groups = self.view(record, "start", expected="idle", independent=True)
        activity = self.view(record, "start", package=BREAKDOWN, expected="idle", independent=True)
        self.assertEqual((groups["status"], activity["status"]), ("paused", "paused"))
        self.assertEqual((groups["reason"], activity["reason"]), ("budget", "budget"))
        self.assertEqual(self.view(record, independent=True), groups)
        self.assertEqual(self.view(record)["status"], "idle")
        self.view(record, "resume", expected=activity["token"], independent=True, code=76)
        self.view(record, "start", expected="idle", independent=True, code=76)
        self.assertEqual(self.finish_view(record, groups, independent=True)["rows"], 4100)
        self.assertEqual(self.view(record, package=BREAKDOWN, independent=True), activity)
        finished = self.finish_view(record, activity, package=BREAKDOWN, independent=True)
        self.assertEqual((finished["status"], finished["breakdown"]["tools"]), ("complete", 4100))
        self.assertEqual(self.view(record, independent=True)["groups"]["tools"], 4100)

    def test_independent_desktop_preserves_matching_legacy_reports_and_never_chooses_a_path(self):
        record, _, _ = self.fixture(1)
        old = self.view(record, "start", expected="idle")
        self.assertEqual(self.view(record, independent=True), old)
        self.assertEqual(self.view(record, package=BREAKDOWN, independent=True)["status"], "idle")
        self.view(record, "start", package=BREAKDOWN, expected="idle", independent=True)
        for key, value in (("slot", 0), ("independent", "../other"), ("independent", None)):
            request = self.view_request(record)
            request["view"][key] = value
            reply = self.invoke_job("inspect", request)
            self.assertEqual((reply.returncode, reply.stdout), (1, ""))
        self.assertEqual(self.view(record), old)

    def test_full_desktop_store_needs_a_current_replacement_review(self):
        record, _, _ = self.fixture(1)
        directory = self.state / "activity-summary-v1"

        def custom(index, verb, expected=None):
            package = GROUPS.replace("studio.groups", f"studio.sample-{index}")
            request = self.view_request(record, package=package, expected=expected)
            request["view"]["independent"] = True
            return self.invoke_job(verb, request)

        for index in range(16):
            self.assertEqual(custom(index, "start", "idle").returncode, 0)
        self.assertEqual(len(list(directory.glob("report-*.json"))), 16)
        other = self.view(record, independent=True)
        self.assertEqual((other["status"], other["active"]), ("other", False))
        self.view(record, "start", expected="idle", independent=True, code=76)
        self.view(record, "start", package=BREAKDOWN, expected=other["token"], independent=True, code=76)
        self.view(record, "start", expected=other["token"], independent=True)
        self.assertEqual(len(list(directory.glob("report-*.json"))), 16)
        self.assertEqual(self.view(record, independent=True)["status"], "complete")
        self.assertEqual(json.loads(custom(15, "inspect").stdout)["status"], "complete")

    def test_interrupted_desktop_report_cannot_borrow_a_second_reports_lease(self):
        record, _, _ = self.fixture(4100)
        directory = self.state / "activity-summary-v1"
        self.view(record, "start", expected="idle", independent=True)
        second = self.view(record, "start", expected="idle", package=BREAKDOWN, independent=True)
        # Simulate the last committed page before a worker exit. The other
        # slot owns the worker lease while the interrupted job is inspected.
        path = directory / "report-0.json"
        saved = json.loads(path.read_text())
        saved["phase"] = {"status": "running"}
        saved["attempt"] = str(uuid.uuid4())
        path.write_text(json.dumps(saved))
        with ExitStack() as stack:
            for name in ("worker.lock", "package.lock", "report-1.lock"):
                stack.enter_context(lock_worker(directory / name))
            paused = self.view(record, independent=True)
            self.assertEqual((paused["status"], paused["reason"]), ("paused", "interrupted"))
            self.view(record, "resume", independent=True, expected=paused["token"], code=75)
        done = self.finish_view(record, paused, independent=True)
        self.assertEqual((done["status"], done["rows"]), ("complete", 4100))
        self.assertEqual(self.view(record, independent=True, package=BREAKDOWN), second)

    def running_view(self, worker, record, after=0):
        end = time.monotonic() + 5
        while worker.poll() is None and time.monotonic() < end:
            current = self.view(record)
            if current["status"] == "running" and current["rows"] > after:
                return current
            time.sleep(0.01)
        if worker.poll() is not None:
            out, err = worker.communicate(timeout=10)
            self.fail(f"Desktop worker exited before inspection ({worker.returncode}): {err or out}")
        self.fail("Desktop worker did not advance between inspections")

    def test_desktop_running_review_allows_progress_before_pause(self):
        record, _, _ = self.fixture(4096)
        worker = self.spawn_worker(self.view_request(record, expected="idle"))
        first = self.running_view(worker, record)
        progress = self.running_view(worker, record, after=first["rows"])
        self.assertEqual(progress["token"], first["token"])
        foreign = self.view(record, package=BREAKDOWN)
        self.assertEqual((foreign["status"], foreign["active"]), ("other", True))
        self.view(record, "start", expected=first["token"], code=75)
        self.view(record, "resume", expected=first["token"], code=75)
        requested = self.view(record, "pause", expected=first["token"])
        self.assertEqual(requested["status"], "pausing")
        self.assertGreater(requested["rows"], first["rows"])
        out, err = worker.communicate(timeout=10)
        self.assertEqual(worker.returncode, 0, err)
        paused = self.view(record)
        self.assertEqual(paused, json.loads(out))
        self.assertEqual((paused["status"], paused["reason"]), ("paused", "requested"))
        self.assertEqual(paused["rows"], requested["rows"])
        self.view(record, "resume", expected=first["token"], code=76)
        # A delayed pause from the previous invocation must not stop resume.
        worker = self.spawn_worker(self.view_request(record, expected=paused["token"]), "resume")
        active = self.running_view(worker, record)
        self.assertNotEqual(active["token"], first["token"])
        self.view(record, "pause", expected=first["token"], code=76)
        out, err = worker.communicate(timeout=10)
        self.assertEqual(worker.returncode, 0, err)
        done = self.view(record)
        self.assertEqual(done, json.loads(out))
        done = self.finish_view(record, paused, result=done)
        self.assertEqual((done["status"], done["rows"]), ("complete", 4096))


if __name__ == "__main__":
    unittest.main()
