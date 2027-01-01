"""Measured C unit reuse in disposable Git worktrees. No owner CLI or credentials."""

from dataclasses import replace
import hashlib
import os
from pathlib import Path
import shutil
import sys
import unittest
from unittest.mock import patch

import compile_units
import measurements
import runner
import test_runner


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


SOURCES = ["src/main.c", "src/value.c"]
HEADER = "src/answer.h"
EMPTY = [None, None]
COMPILE = [["/usr/bin/cc", "-I/src", "-c", "/src/" + path, "-o", f"/tmp/unit{i}.o"]
           for i, path in enumerate(SOURCES)]
LINK = ["/usr/bin/cc", "/src/unit0.o", "/src/unit1.o", "-o", "/tmp/program"]
SMOKE = ["/artifact", "smoke"]
EXTRA = ["/artifact", "full"]


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and all(Path("/usr/bin", name).is_file() for name in ("git", "cc")),
                     "Linux, Git, cc and opted-in Bubblewrap required")
class ObjectCache(unittest.TestCase):
    def setUp(self):
        case = self.case = test_runner.Runner()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.db = case.host.db
        self.step = 1
        base = case.head
        (case.repo / SOURCES[0]).write_bytes(
            b'#include "src/answer.h"\n#include <stdio.h>\nint main(void) { printf("%d\\n", answer()); }\n')
        (case.repo / SOURCES[1]).write_bytes(
            b'#include "src/answer.h"\nint answer(void) { return ANSWER; }\n')
        (case.repo / HEADER).write_bytes(b"#define ANSWER 42\nint answer(void);\n")
        case.commit()
        self.job = replace(case.job, base=base, head=case.head)
        case.spec.update(buildCacheSeconds=0, build=dict(
            argv=["/usr/bin/cc"], output="program", seconds=15, memoryMiB=512, sha256="0" * 64,
            units=dict(sources=SOURCES, headers=[HEADER], cacheSeconds=120)))
        for suite, argv in zip(case.spec["suites"], (SMOKE, EXTRA)):
            suite.update(argv=argv, stdoutSha256=digest(b"42\n"))
        self.original = self.pin(case.repo)

    def pin(self, checkout):
        """Create independent expected pins before measuring calls made by the operator."""
        for name in [*SOURCES, HEADER]:
            (checkout / name).chmod(0o644)  # Match the runner's Git projection even under umask 077.
        build = self.case.spec["build"]
        platform = runner.sandbox.toolchain([build])

        def invoke(tree, step, deadline):
            return runner.sandbox.execute(platform, tree, step, deadline=deadline)

        result, binary, objects = compile_units.build(build, checkout, {}, invoke)
        self.assertEqual(result["state"], "passed", result)
        build["sha256"] = digest(binary)
        self.case.save()
        return [digest(objects[i]) for i in range(len(SOURCES))]

    def next_job(self, job=None, **changes):
        self.step += 1
        return replace(job or self.job, ticket=self.case.next_gate(self.step), **changes)

    def measured(self, job, reuse, *, verdict="pass", suites=None):
        proposal = self.case.plan(job)
        scope = proposal["scope"]
        self.assertEqual(scope["objectReuse"], reuse)
        self.assertIsNone(scope["reuse"])
        self.assertIsNone(scope["buildReuse"])
        expected = [cmd for cmd, hit in zip(COMPILE, reuse) if hit is None] + [LINK]
        if suites is None:
            suites = [SMOKE, EXTRA] if job.full else [SMOKE]
        with patch.object(runner.sandbox, "execute", wraps=runner.sandbox.execute) as execute:
            result = self.case.execute(job, proposal)
        # Ignore the empty readiness probe. Count the actual compiler, linker and suite launches.
        commands = [call.args[2]["argv"] for call in execute.call_args_list if len(call.args) > 2]
        self.assertEqual(commands, expected + suites)
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["scope"], scope)
        self.assertEqual(result["receipt"]["verdict"], verdict)
        if verdict == "pass":
            self.assertEqual(result["receipt"]["artifactSha256"], self.case.spec["build"]["sha256"])
        return result

    def seed(self):
        first = self.measured(self.job, EMPTY)
        self.assertEqual(first["receipt"]["objects"], self.original)
        blobs = self.db.execute("SELECT ticket, object FROM whitewh_objects").fetchall()
        self.assertCountEqual([(t, digest(raw)) for t, raw in blobs],
                              [(self.job.ticket, sha) for sha in self.original])
        return first

    @staticmethod
    def refs(result):
        record = result["receipt"]
        return [dict(ticket=result["scope"]["ticket"], sha256=sha, measuredAt=record["measuredAt"],
                     evidenceSha256=result["evidenceSha256"]) for sha in record["objects"]]

    def test_journal_delay_does_not_exhaust_the_unit_and_link_budget(self):
        self.case.spec["build"]["seconds"] = 1
        self.case.save()
        with test_runner.fixtures.concurrent_pump(self.case.host, "whitewh_runs", writes=(2,)) as delayed:
            self.measured(self.job, [None, None])
        self.assertEqual(delayed, {2, "notify"})

    def test_changed_unit_across_commits_reuses_only_original_objects_and_preserves_history(self):
        origin = self.seed()
        other = self.case.root.parent / "linked"
        runner.git(self.job.repo, "worktree", "add", "--detach", str(other), self.job.head)
        # Keep suite expectations constant while changing the compiled object's contents.
        with (other / SOURCES[1]).open("ab") as stream:
            stream.write(b'const char version[] = "second";\n')
        runner.git(other, "commit", "-am", "Change one unit")
        head = runner.git(other, "rev-parse", "HEAD").decode().strip()
        self.assertNotEqual(head, self.job.head)
        expected = self.pin(other)
        self.assertEqual(expected[0], self.original[0])
        self.assertNotEqual(expected[1], self.original[1])
        self.assertNotEqual(self.case.spec["build"]["sha256"], origin["receipt"]["artifactSha256"])
        job = self.next_job(repo=other, head=head, base=self.job.head)
        reuse = [self.refs(origin)[0], None]
        hit = self.measured(job, reuse)
        self.assertNotEqual(origin["scope"]["source"]["checkout"], hit["scope"]["source"]["checkout"])
        self.assertEqual(hit["receipt"]["objects"], expected)
        # Even the fresh unit from a mixed result cannot become someone else's origin.
        again = self.next_job(job)
        self.assertEqual(self.measured(again, reuse)["receipt"]["objects"], expected)
        self.assertEqual(runner.clear_build_cache(self.case.host), {"cleared": 2})
        self.assertEqual(runner.status(self.case.root, job.ticket), hit)
        with self.case.host._lock():
            self.assertEqual(runner.verified(self.case.host, job.ticket)["task"], 2)
            view = measurements.inspect(self.case.host)
        self.assertEqual([(i["objectCount"], i["reusedObjects"]) for i in view["items"]],
                         [(2, 1), (2, 1), (2, 0)])
        for result in (origin, hit):
            self.assertNotIn(result["scope"]["ticket"], str(view))
            self.assertNotIn(result["request"], str(view))
            for key in result["scope"]["objectInputs"] + result["receipt"]["objects"]:
                self.assertNotIn(key, str(view))
        self.assertEqual(self.case.plan(self.next_job(job))["scope"]["objectReuse"], EMPTY)

    def test_shared_header_change_invalidates_both_even_for_identical_link_output(self):
        self.seed()
        with (self.job.repo / HEADER).open("ab") as stream:
            stream.write(b"/* update shared contract */\n")
        self.case.commit()
        job = self.next_job(base=self.job.head, head=self.case.head)
        self.assertEqual(self.measured(job, EMPTY)["receipt"]["objects"], self.original)

    def test_equal_commits_in_another_repository_or_different_toolchain_do_not_match(self):
        first = self.seed()
        job = self.next_job()
        other = self.case.root.parent / "separate"
        other.mkdir()
        runner.git(other, "init", "--template=")
        common, _ = runner.source.repository(job.repo)
        shutil.copytree(common / "objects", other / ".git/objects", dirs_exist_ok=True)
        (other / ".git/HEAD").write_text(job.head + "\n")
        self.assertEqual(self.case.plan(replace(job, repo=other))["scope"]["objectReuse"], EMPTY)
        platform = runner.sandbox.toolchain([self.case.spec["build"]])
        platform["tools"]["cc"] = "0" * 64
        with patch.object(runner.sandbox, "toolchain", return_value=platform):
            self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], EMPTY)
        self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], self.refs(first))

    def test_contract_covers_unselected_suites_and_full_and_fresh_force_compilation(self):
        first = self.seed()
        job = self.next_job()
        for step in (self.case.spec["build"], self.case.spec["suites"][1]):
            step["seconds"] += 1
            self.case.save()
            self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], EMPTY)
            step["seconds"] -= 1
        self.case.save()
        self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], self.refs(first))
        forced = self.measured(replace(job, fresh=True), EMPTY)
        another = self.next_job()
        self.assertEqual(self.case.plan(another)["scope"]["objectReuse"], self.refs(forced))
        full = self.measured(replace(another, base=None, full=True), EMPTY)
        self.assertEqual(full["receipt"]["objects"], self.original)
        self.measured(self.next_job(), self.refs(full))

    def test_expiry_clock_reversal_and_missing_row_do_not_launder_a_hit(self):
        first = self.seed()
        job = self.next_job()
        refs = self.refs(first)
        for delta in (-1, 121):
            with patch.object(runner.time, "time", return_value=refs[0]["measuredAt"] + delta):
                self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], EMPTY)
        reviewed = self.case.plan(job)
        self.assertEqual(reviewed["scope"]["objectReuse"], refs)
        with self.db:
            rows = self.db.execute("SELECT key, object FROM whitewh_objects").fetchall()
            key, = [name for name, blob in rows if digest(blob) == self.original[0]]
            self.db.execute("DELETE FROM whitewh_objects WHERE key=?", (key,))
        with self.assertRaisesRegex(runner.ReviewError, "different_proposal"):
            self.case.execute(job, reviewed)
        self.assertEqual(runner.status(self.case.root, job.ticket), {"status": "missing"})
        self.measured(job, [None, refs[1]])

    def test_corruption_after_preview_blocks_admission_and_fresh_rebuild_repairs_it(self):
        self.seed()
        job = self.next_job()
        reviewed = self.case.plan(job)
        execute = runner.sandbox.execute

        def damage(*args, **kwargs):
            self.assertEqual(len(args), 1)  # Only the sandbox readiness probe may run.
            result = execute(*args, **kwargs)
            with self.db:
                self.db.execute("UPDATE whitewh_objects SET object=?", (b"damaged",))
            return result

        with patch.object(runner.sandbox, "execute", side_effect=damage) as calls, \
                self.assertRaisesRegex(runner.ReviewError, "corrupt_object"):
            self.case.execute(job, reviewed)
        self.assertEqual(calls.call_count, 1)
        self.assertEqual(runner.status(self.case.root, job.ticket), {"status": "missing"})
        with self.assertRaisesRegex(runner.ReviewError, "corrupt_object"):
            self.case.plan(job)
        forced = self.measured(replace(job, fresh=True), EMPTY)
        self.assertEqual(self.case.plan(self.next_job())["scope"]["objectReuse"], self.refs(forced))

    def test_expiry_during_readiness_probe_blocks_the_reviewed_hits_before_admission(self):
        refs = self.refs(self.seed())
        job = self.next_job()
        review = self.case.plan(job)
        execute = runner.sandbox.execute

        def expire(*args, **kwargs):
            self.assertEqual(len(args), 1)
            result = execute(*args, **kwargs)
            clock.return_value += 2
            return result

        with patch.object(runner.time, "time", return_value=refs[0]["measuredAt"] + 119) as clock, \
                patch.object(runner.sandbox, "execute", side_effect=expire), \
                self.assertRaisesRegex(runner.ReviewError, "changed_object_cache"):
            self.case.execute(job, review)
        self.assertEqual(runner.status(self.case.root, job.ticket), {"status": "missing"})

    def test_expiry_after_admission_preserves_the_measured_pass_but_prevents_new_hits(self):
        refs = self.refs(self.seed())
        job = self.next_job()
        execute = runner.sandbox.execute
        start = refs[0]["measuredAt"]

        def cross_deadline(*args, **kwargs):
            if len(args) > 2 and args[2]["argv"] == LINK:
                clock.return_value = start + 121
            return execute(*args, **kwargs)

        with patch.object(runner.time, "time", return_value=start + 119) as clock, \
                patch.object(runner.sandbox, "execute", side_effect=cross_deadline):
            hit = self.measured(job, refs)
            self.assertEqual(clock.return_value, start + 121)
            self.assertEqual(runner.status(self.case.root, job.ticket), hit)
            self.assertEqual(self.case.plan(self.next_job())["scope"]["objectReuse"], EMPTY)

    def test_eviction_during_link_preserves_admitted_objects_without_republishing_them(self):
        refs = self.refs(self.seed())
        job = self.next_job()
        execute = runner.sandbox.execute

        def evict(*args, **kwargs):
            if len(args) > 2 and args[2]["argv"] == LINK:
                self.assertEqual(runner.clear_build_cache(self.case.host), {"cleared": 2})
            return execute(*args, **kwargs)

        with patch.object(runner.sandbox, "execute", side_effect=evict):
            hit = self.measured(job, refs)
        self.assertEqual(runner.status(self.case.root, job.ticket), hit)
        self.assertEqual(self.case.plan(self.next_job())["scope"]["objectReuse"], EMPTY)

    def test_missing_origin_proof_is_not_a_cache_miss_or_valid_history(self):
        first = self.seed()
        job = self.next_job()
        self.measured(job, self.refs(first))
        later = self.next_job()
        # A previous hit contains the same digests, but it is never an admissible origin.
        with self.db:
            self.db.execute("UPDATE whitewh_objects SET ticket=?", (job.ticket,))
        with self.assertRaisesRegex(runner.ReviewError, "invalid_object_reuse"):
            self.case.plan(later)
        with self.db:
            self.db.execute("UPDATE whitewh_objects SET ticket=?", (self.job.ticket,))
            self.db.execute("DELETE FROM notifications WHERE request=?", (first["request"],))
        with self.assertRaisesRegex(runner.ReviewError, "invalid_object_origin"):
            self.case.plan(later)
        with self.assertRaisesRegex(runner.ReviewError, "invalid_object_origin"):
            runner.status(self.case.root, job.ticket)
        self.measured(replace(later, fresh=True), EMPTY)

    def test_wrong_expected_binary_stops_after_link_even_with_two_valid_hits(self):
        first = self.seed()
        self.case.spec["build"]["sha256"] = "0" * 64
        self.case.save()
        failed = self.measured(self.next_job(), self.refs(first), verdict="fail", suites=[])
        self.assertEqual(failed["receipt"]["steps"][0]["state"], "wrong_artifact")
        self.assertEqual(failed["receipt"]["artifactSha256"], first["receipt"]["artifactSha256"])

    def test_failed_suite_cannot_seed_objects(self):
        self.case.spec["suites"][0]["stdoutSha256"] = "0" * 64
        self.case.save()
        self.measured(self.job, EMPTY, verdict="fail")
        if self.case.host._has("whitewh_objects"):
            self.assertFalse(self.db.execute("SELECT 1 FROM whitewh_objects LIMIT 1").fetchone())

    def test_units_require_pinned_local_commits_and_exclude_other_cache_modes(self):
        spec = self.case.spec
        for name in ("cacheSeconds", "buildCacheSeconds"):
            spec[name] = 60
            self.case.save()
            with self.assertRaisesRegex(runner.ReviewError, "conflicting_caches"):
                self.case.plan(self.job)
            spec[name] = 0
        pin = spec["build"].pop("sha256")
        self.case.save()
        with self.assertRaisesRegex(runner.ReviewError, "output_pin_required"):
            self.case.plan(self.job)
        spec["build"]["sha256"] = pin
        self.case.save()
        with (self.job.repo / SOURCES[0]).open("ab") as stream:
            stream.write(b"/* local edit */\n")
        for job in (replace(self.job, files=(SOURCES[0],)), replace(self.job, assets=self.case.recipe)):
            with self.assertRaisesRegex(runner.ReviewError, "local_committed_units_only"):
                self.case.plan(job)
        with self.assertRaisesRegex(runner.ReviewError, "local_committed_units_only"):
            runner._prepare(self.case.host, self.job, remote=True)
        self.assertEqual(runner.status(self.case.root, self.job.ticket), {"status": "missing"})
