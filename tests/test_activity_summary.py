"""Owner-only Activity summaries against a private synthetic journal."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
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
        ]:
            with self.subTest(args=args):
                result = self.invoke(args, {})
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Activity summaries are local only", result.stderr)
                self.assertFalse(result.stdout)
        self.assertNotEqual(self.invoke([*ARGS, "--read-only"], {}).returncode, 0)
        self.assertNotEqual(self.invoke(ARGS, {"schema": 1, "name": "missing", "unknown": 1}).returncode, 0)
        self.assertFalse((self.state / "events.sqlite3").exists())
        self.assertFalse((self.state / "analytics").exists())

    @unittest.skipIf(os.name == "nt", "A control console has no local session journal")
    def test_page_resume_across_processes_without_collecting_or_revealing_messages(self):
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
                for i in range(1, 131)
            ])
            db.commit()
        original = journal.read_bytes()
        request = dict(schema=1, name=name)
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


if __name__ == "__main__":
    unittest.main()
