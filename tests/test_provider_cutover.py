"""Opt-in joint qualification with a single disposable Linux profile.

HGS_TEST_BIN must be the stripped CLI. ZERUS_FIXTURE_TASKS_BIN supplies the
original CLI for the source records and the first and last desktop service.
Both binaries remain unchanged. Only the private service copy is replaced.
"""
from contextlib import closing
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

import test_desktop_handover as service
import test_provider_workflow as workflow


@unittest.skipUnless(os.getenv("ZERUS_FIXTURE_TASKS_BIN"), "requires both workflow assemblies")
class Cutover(workflow.Workflow):
    def setUp(self):
        # The service refuses even a private HOME outside the handover namespace.
        original = tempfile.mkdtemp

        def private_home(*args, **kwargs):
            if kwargs.get("prefix") == "hgs-pause-":
                kwargs.update(prefix="zerus-handoff-", dir="/tmp")
            return original(*args, **kwargs)

        with patch.object(tempfile, "mkdtemp", private_home):
            super().setUp()
        self.assertNotEqual(self.seed_cli, self.cli)
        self.enterContext(patch.object(service.kernel, "HGS", self.seed_cli))
        with patch.object(sys, "path", [str(workflow.test_pause.REPO / "examples/foundry"), *sys.path]):
            import import_project
        self.importer = import_project
        self.entrypoints = (self.seed_cli, self.cli, workflow.test_pause.REPO / "examples/foundry/import_project.py")
        self.before = list(map(workflow.digest, self.entrypoints))
        self.epochs = []
        self.server = s = service.Handover(methodName="test_replace_and_restore")
        self.addCleanup(s.doCleanups)
        s.root = self.root
        s.desktop = self.root / "state/desktop"
        s.selected = self.root / "bin/hgs"
        s.core = self.cli
        (self.root / "cfg").rename(self.root / "config")
        (self.root / "config").chmod(0o700)
        for directory in ("bin", "tmp", "tmux"):
            (self.root / directory).mkdir(mode=0o700)
        index = self.root / "state/listing-metadata"
        index.mkdir(mode=0o700, exist_ok=True)
        index.chmod(0o700)
        disabled = index / "disabled"
        disabled.write_text("1\n")
        disabled.chmod(0o600)
        self.test.fixture.env["HGS_CONFIG_DIR"] = str(self.root / "config")
        # No inherited session bus, display, peer list or outer tmux socket.
        s.env = dict(self.test.fixture.env, TMPDIR=str(self.root / "tmp"),
                     XDG_RUNTIME_DIR=str(self.root / "tmp"), TMUX_TMPDIR=str(self.root / "tmux"),
                     DBUS_SESSION_BUS_ADDRESS="unix:path=" + str(self.root / "tmp/no-bus"))

    def seed_tasks(self, call, env):
        keys = [json.loads(call("task", "add", "--project", "orchard", "--json",
                                body=f"Check output for batch {i}"))["task"]["uuid"] for i in range(30)]
        call("task", "comment", keys[0], "--project", self.test.project, "--json", body="Preserve the initial handover note.")

        def read():
            return {key: json.loads(call("task", "get", key, "--project", self.test.project, "--history-limit",
                                         "80", "--attachments", "metadata", "--json"))["task"] for key in keys}

        self.original = read()
        mapping = [dict(uuid=key, history_revision=self.original[key]["history_revision"], add=i % 9 + 1)
                   for i, key in enumerate(keys)]
        # Offline reads rotate the CLI's bounded history cache. Verify all
        # documents across that export before freezing the runtime file hashes.
        self.draft = self.root / "import"
        self.assertEqual(self.importer.import_project(self.draft, self.test.project, self.seed_cli,
                                                     mapping=mapping, env=env), "imported")
        self.assertEqual(read(), self.original)
        return read

    def snapshot(self, *, initial=False):
        if initial:
            self.switch(self.seed_cli)
        teams = self.root / "state/teams"
        # A regular preview service creates its own ledgers on first use.
        # Compare their complete logical contents at both running endpoints.
        # SQLite's WAL and shared locks can change just by opening a reader.
        stores = {"member-launch-v1.sqlite3": "launch_health", "actor-v1.sqlite3": "actor_rows"}
        records = {}
        if (teams / "preview").exists():
            for name, table in stores.items():
                path = teams / name

                def ready():
                    if not path.exists():
                        return False
                    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                        return db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?",
                                          (table,)).fetchone()

                self.test.fixture.wait(ready)
                with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                    db.execute("BEGIN")
                    records[name] = list(db.iterdump())
        files = super().snapshot()
        for name in records:
            for suffix in ("", "-wal", "-shm"):
                files.pop("teams/" + name + suffix, None)
        return files, records

    def install(self, name, *args):
        host = super().install(name, *args)
        if name == "foundry":
            # Private, newly created installation. No worker has been started.
            self.assertFalse(host.state_dir.exists())
            self.draft.rename(host.state_dir)
        return host

    def switch(self, binary):
        s = self.server
        if self.epochs:
            s.replace(self.child, binary)
        else:
            s.select(binary)
        args = ("serve", "--background") if binary == self.seed_cli else ("qualify-background",)
        self.child, status = s.serve(s.selected, *args, active=True)
        if self.epochs:
            self.assertEqual(status["configuration"], self.epochs[0]["configuration"])
            self.assertEqual(status["generation"], self.epochs[-1]["generation"] + 1)
            self.assertNotIn(status["epoch"], [entry["epoch"] for entry in self.epochs])
        self.epochs.append(status)

    def stage_upgrade(self, batch, v2):
        super().stage_upgrade(batch, v2)
        pending = batch.audit()
        self.switch(self.cli)
        self.assertEqual(batch.audit(), pending)
        self.assertIsNone(self.server.workflow(self.epochs[-1]))

    def restore(self, batch, path):
        history = batch.audit()
        live = self.server.status()
        self.assertEqual(live["epoch"], self.epochs[-1]["epoch"])
        self.assertTrue(live["background_runtime"]["transport_ready"])
        self.assertGreater(live["qualification"]["local_packets_read"], 0)
        self.switch(self.seed_cli)
        self.assertEqual(batch.audit(), history)
        super().restore(batch, path)

    def finish(self, host, size):
        if host.root.name == "foundry":
            with closing(sqlite3.connect((host.state_dir / "checkpoint").as_uri() + "?mode=ro", uri=True)) as db:
                rows = db.execute("SELECT uuid, document FROM source_tasks ORDER BY number LIMIT 31")
                source = {key: json.loads(doc) for key, doc in rows}
                self.assertEqual(list(source), list(self.original))
                self.assertEqual(source, self.original)
        super().finish(host, size)

    def run_batch(self, preview):
        super().run_batch(preview)
        self.assertEqual(len(self.epochs), 3)
        self.assertEqual(self.server.status()["epoch"], self.epochs[-1]["epoch"])
        self.assertEqual(list(map(workflow.digest, self.entrypoints)), self.before)


if __name__ == "__main__":
    unittest.main()
