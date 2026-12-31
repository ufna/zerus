"""Use the Git range from the Work receipt in every downstream Build path."""

from dataclasses import replace
import os
from pathlib import Path
import sys
import unittest

import runner
import source_archive as source
import test_commit_flow
from checkouts import control, git, integration


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and Path("/usr/bin/git").is_file(), "Linux Git and opted-in Bubblewrap worker required")
class CommitBuild(unittest.TestCase):
    def setUp(self):
        trial = self.trial = test_commit_flow.CommitFlow()
        self.addCleanup(trial.doCleanups)
        trial.install(pipeline="release")
        team = trial.team
        report = team.control("watch", "--seconds", "40", "--until-done")
        self.assertEqual(report["gate"], "build")
        self.host = control.OperatorHost(team.batch.operator, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        self.ticket = ticket = self.ticket_file(team)
        recipe = team.batch.home / "recipe.json"
        spec = dict(version=1, cacheSeconds=0, build=dict(
            argv=["/usr/bin/python3", "-ISB", "-c",
                  "open('/tmp/result','wb').write(open('sum.c','rb').read())"],
            seconds=5, memoryMiB=128, output="result"),
            suites=[dict(name="check", paths=["sum.c"], seconds=5, memoryMiB=128,
                         argv=["/usr/bin/python3", "-ISB", "-c",
                               "print(open('/artifact').read().strip())"],
                         stdoutSha256=source._sha(b"/* Work #1 A1 */\n"))])
        recipe.write_bytes(source.canonical(spec))
        recipe.chmod(0o600)
        self.job = runner.Job(ticket, team.worker, trial.heads[1, 1], recipe, full=True)

    def ticket_file(self, team):
        path = team.batch.home / "build"
        team.click("workflow")
        team.click("waiting")
        team.control("view", "--build-file", str(path))
        return path.read_text().strip()

    def test_exact_commit_for_archive_measurement_and_lead(self):
        job = self.job
        archive, _ = source.proposal(self.host, job.repo, job.head, self.ticket)
        approved = runner.plan(self.host, job)
        commit = approved["scope"]["reviewCommit"]
        self.assertEqual(commit, archive["scope"]["reviewCommit"])
        self.assertEqual(commit["head"], job.head)
        self.assertEqual(commit["base"], self.trial.base)
        self.assertEqual(commit["work"], "work-1-1")
        result = runner.run(self.host, job, approved["scopeSha256"])
        self.assertEqual(result["status"], "applied")
        self.trial.finish()
        self.trial.evidence(checks=("Review", "Lead"))
        with self.host._lock():
            self.assertEqual(integration._cleared(self.host, self.ticket)["head"], job.head)

    def test_new_checkout_head_cannot_be_substituted(self):
        job = self.job
        git(job.repo, "commit", "--allow-empty", "-m", "Unreviewed head")
        other = git(job.repo, "rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(source.ReviewError, "different_review_commit"):
            source.proposal(self.host, job.repo, other, self.ticket)
        with self.assertRaisesRegex(source.ReviewError, "different_review_commit"):
            runner.plan(self.host, replace(job, head=other))
        self.assertIsNone(runner._row(self.host.db, self.ticket))

    def test_overlay_cannot_change_pinned_build(self):
        (self.job.repo / "sum.c").write_text("different\n")
        job = replace(self.job, full=False, base=self.trial.base, files=("sum.c",))
        with self.assertRaisesRegex(source.ReviewError, "different_review_commit"):
            runner.plan(self.host, job)

    def test_absent_or_mismatched_confirmed_receipt_is_not_evidence(self):
        with self.host.db:
            self.host.db.execute("UPDATE effects SET result=NULL WHERE id='work-1-1'")
        with self.assertRaisesRegex(source.ReviewError, "unverified_commit"):
            runner.plan(self.host, self.job)


if __name__ == "__main__":
    unittest.main()
