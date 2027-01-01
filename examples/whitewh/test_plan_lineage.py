"""A Build ticket stays with its original draft across same-schema program changes."""

import sys
import time
import unittest
from unittest.mock import patch
import uuid

import configure
import source_archive
import test_new_team
from test_roster import destinations
import test_whitewh


class PlanLineage(unittest.TestCase):
    def test_build_rejects_another_plan_even_with_the_same_task_and_roster(self):
        app = test_whitewh.WhiteWh()
        app.setUp()
        self.addCleanup(app.doCleanups)
        root = app.path.parent.resolve()
        task = test_new_team.task("Package examples", pipeline="release")
        plan = dict(test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"],
                    phases=[dict(name="Publish", barrier=True, tasks=[task])])
        source = root / "plan.py"
        source.write_bytes(configure.render(4, plan=plan))
        review = dict(package="whitewh.teams", project=str(uuid.uuid4()), targets=destinations(root, 4),
                      sha256=source_archive._sha(source.read_bytes()), expires=int(time.time()) + 600, limit=128)
        host = source_archive.session_host.Host.prepare(root / "host", source, review, cli="/usr/bin/false")
        self.addCleanup(host.close)
        # Activate only this disposable journal. Use the scripted port for all work.
        with host.db:
            host.db.execute("UPDATE installation SET state='active'")
        host.state_dir.mkdir(mode=0o700)
        app.path = host.state_dir / "checkpoint"
        app.owner.targets = list(host.targets)
        with patch.object(test_whitewh.w, "PLAN", plan):
            app.click("approve")
            ticket = app.state("build")["ticket"]
        if sys.platform == "darwin":
            with self.assertRaisesRegex(source_archive.ReviewError, "^wrong_installation$"):
                source_archive.gate(host, ticket)

        replacement = configure.render(4, plan=dict(plan, goal="Publish a different guide"))
        self.assertTrue(configure.recognized(replacement))
        # Model the desktop registration for both reads. Keep the installation
        # and checkpoint checks live so a registration error cannot pass for
        # rejection of the replacement plan.
        with patch.object(host, "record", {"id": review["package"]}, create=True):
            self.assertEqual(source_archive.gate(host, ticket)["program"], review["sha256"])
            with host.db:
                host.db.execute("UPDATE installation SET program=?,digest=?",
                                (replacement, source_archive._sha(replacement)))
            with self.assertRaisesRegex(source_archive.ReviewError, "^unsupported_checkpoint$"):
                source_archive.gate(host, ticket)
