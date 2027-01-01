"""Private synthetic runner journals. No grants, sessions, repositories or live operators."""

import os
from pathlib import Path
import secrets
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

import console_history as console
import runner


class ConsoleHistory(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.path = self.root / "operator.db"
        self.path.touch(mode=0o600)
        self.db = sqlite3.connect(self.path)
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE control(seq INTEGER PRIMARY KEY, generation, project, package,
                                 request, action, outcome, input_digest);
            INSERT INTO control(generation,project,package) VALUES('gen','project','whitewh.teams');
            CREATE INDEX whitewh_note ON control(request) WHERE action='notify';
            CREATE TABLE notifications(request TEXT PRIMARY KEY, activation, digest, status);
            CREATE TABLE whitewh_runs(ticket TEXT PRIMARY KEY, request, scope, approved, cache_key, measured);
            CREATE TABLE whitewh_receipts(ticket TEXT PRIMARY KEY, receipt, payload);
        """)

    def register(self, task, *, steps=None, verdict="pass", delivery="applied", full=False, count=1,
                 artifact=b"program", reuse=None):
        ticket, request = secrets.token_hex(16), secrets.token_hex(16)
        names = ["build", *[f"private-suite-{n}" for n in range(count)]]
        scope = dict(ticket=ticket, installation="gen", generation="gen", project="project", task=task,
                     attempt=1, full=full, fresh=full, program="provider", selected=0, selection=[],
                     source=dict(repository="private-project", head="1" * 40), runner="runner",
                     recipeSha256="a" * 64, platformSha256="b" * 64, snapshotSha256="c" * 64,
                     steps=[dict(name=name, expected=None, retries=1) for name in names],
                     cacheSeconds=60, reuse=reuse)
        approval = runner._digest(scope)
        with self.db:
            self.db.execute("INSERT INTO whitewh_runs VALUES(?,?,?,?,?,?)",
                            (ticket, request, runner.canonical(scope), approval, runner._cache_key(scope), not reuse))
            if verdict is None:
                return ticket
            if steps is None:
                steps = [dict(state="passed", exit=0, stdoutSha256="d" * 64) for _ in names]
            receipt = dict(request=request, scopeSha256=approval, verdict=verdict, measuredAt=1700000000,
                           artifactSha256=runner._sha(artifact) if artifact else None, artifactBytes=len(artifact),
                           steps=[dict(step, name=name) for name, step in zip(names, steps)])
            payload = f"{ticket} {verdict} {runner._digest(receipt)}"
            self.db.execute("INSERT INTO whitewh_receipts VALUES(?,?,?)", (ticket, runner.canonical(receipt), payload))
            if delivery:
                digest = runner._sha(payload.encode())
                self.db.execute("INSERT INTO notifications VALUES(?,'gen',?,?)", (request, digest, delivery))
                for state in (["unknown"] if delivery == "unknown" else ["unknown", delivery]):
                    self.db.execute("""INSERT INTO control(generation,request,action,outcome,input_digest)
                                       VALUES('gen',?,'notify',?,?)""", (request, state, digest))
        return ticket

    def page(self, index=0, more=False):
        before = self.path.read_bytes()
        rows, has_next = console.rows(self.root, index)
        self.assertEqual(self.path.read_bytes(), before)
        self.assertIs(has_next, more)
        self.assertTrue(1 <= len(rows) <= 11)
        for row in rows:
            self.assertEqual(set(row), {"label", "value"})
            for value in row.values():
                self.assertTrue(0 < len(value) <= 80 and value.isascii() and value.isprintable())
        self.assertNotIn("private", str(rows))
        self.assertNotIn(str(self.root), str(rows))
        return rows

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_isolated_artifact_and_test_without_ticket_or_diagnostics(self):
        source = self.root / "source"
        source.mkdir(mode=0o700)
        (source / "data").write_bytes(b"fixture")
        build = dict(argv=["/usr/bin/python3", "-ISB", "-c",
                           "open('/tmp/result','wb').write(open('data','rb').read())"],
                     output="result", seconds=5, memoryMiB=128)
        test = dict(argv=["/usr/bin/python3", "-ISB", "-c",
                          "assert open('/artifact','rb').read()==b'fixture'; print('private output')"],
                    seconds=5, memoryMiB=128)
        platform = runner.sandbox.toolchain([build, test])
        built, artifact = runner.sandbox.execute(platform, source, build)
        self.assertEqual(artifact, b"fixture")
        binary = self.root / "binary"
        binary.write_bytes(artifact)
        checked, _ = runner.sandbox.execute(platform, source, test, binary)
        self.assertEqual(checked["state"], "passed")
        ticket = self.register(1, steps=[built, checked], artifact=artifact, full=True)
        rows = self.page()
        self.assertNotIn(ticket, str(rows))
        self.assertIn("full", rows[1]["label"])
        self.assertIn("verdict pass / delivery applied", rows[1]["value"])
        self.assertIn(runner._sha(artifact)[:12], rows[2]["label"])
        self.assertEqual(rows[2]["value"], "1 passed")

    def test_missing_receipt_failed_build_flaky_and_uncertain_delivery(self):
        self.register(1, verdict=None)
        self.register(2, steps=[dict(state="crashed")], artifact=b"", verdict="fail", delivery="unknown")
        self.register(3, count=3, steps=[dict(state="passed"), dict(state="passed"),
                      dict(state="flaky", attempts=[dict(state="failed", exit=1), dict(state="passed", exit=0)])],
                      verdict="fail")
        self.register(4, delivery=None)
        rows = self.page()
        self.assertIn("affected", rows[1]["label"])
        self.assertIn("verdict pass / delivery unconfirmed", rows[1]["value"])
        self.assertEqual(rows[4]["value"], "1 passed / 1 flaky / 1 not run")
        self.assertIn("Build crashed / verdict fail / delivery unknown", rows[5]["value"])
        self.assertIn("no artifact", rows[6]["label"])
        self.assertIn("No receipt", rows[7]["value"])
        self.assertEqual(rows[8]["value"], "1 unconfirmed")

    def test_cached_results_are_distinct_from_new_measurements(self):
        ticket = self.register(1)
        prior = runner.status(self.root, ticket)
        self.register(2, steps=[], reuse=dict(ticket=ticket, evidenceSha256=prior["evidenceSha256"]))
        rows = self.page()
        self.assertIn("Build reused", rows[1]["value"])
        self.assertEqual(rows[2]["value"], "1 reused")
        self.assertNotIn(ticket, str(rows))
        self.assertEqual(rows[4]["value"], "1 passed")

    def test_fixed_recent_window_stops_before_an_unrelated_older_receipt(self):
        self.assertIn("No reservations", self.page()[0]["value"])
        for n in range(1, 22):
            self.register(n)
        with self.db:
            self.db.execute("UPDATE whitewh_receipts SET payload='private' WHERE rowid=1")
        with patch.object(runner, "history", wraps=runner.history) as history:
            for page in range(4):
                rows = self.page(page, more=page < 3)
                self.assertEqual(len(rows), 11)
                for i, row in enumerate(rows[1::2]):
                    self.assertTrue(row["label"].startswith(f"Task #{21 - 5 * page - i} /"))
            self.assertIn("older runs", rows[0]["value"])
            for index in (-1, True, 4, 10**12):
                self.assertIn("unavailable", self.page(index)[0]["label"])
            self.assertEqual([call.kwargs["limit"] for call in history.call_args_list], [5, 10, 15, 20])

    def test_modified_evidence_or_interrupted_write_never_shows_a_partial_page(self):
        self.register(1)
        with self.db:
            self.db.execute("UPDATE whitewh_receipts SET payload='private'")
        self.register(2)
        self.assertEqual(self.page()[0]["label"], "History unavailable")
        (self.root / "operator.db-journal").touch()
        with patch.object(runner, "history") as history:
            self.assertEqual(self.page()[0]["label"], "History unavailable")
            history.assert_not_called()
        self.assertTrue((self.root / "operator.db-journal").exists())

    def test_completed_write_between_history_and_artifact_read_invalidates_the_page(self):
        self.register(1)
        history = runner.history

        def append(*args, **kwargs):
            page = history(*args, **kwargs)
            self.register(2)
            return page

        with patch.object(runner, "history", side_effect=append):
            rows, more = console.rows(self.root)
        self.assertFalse(more)
        self.assertEqual([row["label"] for row in rows], ["History unavailable"])
        self.assertIn("Task #2", self.page()[1]["label"])

    def test_no_sqlite_sidecars_created_for_a_wal_store(self):
        self.register(1)
        self.assertEqual(self.db.execute("PRAGMA journal_mode=WAL").fetchone()[0], "wal")
        self.db.close()
        self.assertEqual(list(self.root.iterdir()), [self.path])
        self.assertEqual(self.page()[0]["label"], "History unavailable")
        self.assertEqual(list(self.root.iterdir()), [self.path])

    def test_unrecognized_step_does_not_reflect_untrusted_text(self):
        self.register(1, steps=[dict(state="passed"), dict(state="private\noutput")], verdict="fail")
        self.assertEqual(self.page()[0]["label"], "History unavailable")
