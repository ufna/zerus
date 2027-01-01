"""Compiler caches on private Git fixtures. Native programs run only inside Bubblewrap."""

from dataclasses import replace
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import compile_units
import measurements
import runner
from runner import ReviewError, _sha, sandbox
import test_runner
import tools


def build():
    return dict(argv=["/usr/bin/g++"], output="program", seconds=20, memoryMiB=512, sha256="0" * 64,
                units=dict(sources=["src/main.cpp", "src/value.cc"], headers=["src/detail.hpp"],
                           cacheSeconds=900, backend="ccache"))


class CcacheContract(unittest.TestCase):
    def test_only_fixed_compilers_extensions_and_selector(self):
        step = build()
        for driver in ("g++", "c++"):
            compile_units.validate(dict(step, argv=["/usr/bin/" + driver]))
        for argv in ([sandbox.CCACHE], ["/usr/bin/cc"], ["/usr/bin/g++", "-I/tmp"], ["/tmp/g++"]):
            with self.assertRaises(ReviewError):
                compile_units.validate(dict(step, argv=argv))
        for change in (dict(backend=True), dict(backend=""), dict(backend="/usr/bin/ccache"),
                       dict(cacheDir="/tmp/cache"), dict(headers=["../file.hpp"]),
                       dict(sources=["source.cpp", "mixed.c"]), dict(sources=["a.cc", "@args.cc"])):
            with self.assertRaises(ReviewError):
                compile_units.validate(dict(step, units=dict(step["units"], **change)))
        self.assertNotIn("ccache", sandbox.TOOLS)

    def test_candidate_key_still_binds_c_source_contents_and_every_mode(self):
        step = build()
        step["argv"] = ["/usr/bin/cc"]
        step["units"].update(sources=["a.c", "b.c"], headers=["common.h"])
        entries = [(name, 0o644, letter * 40, 100) for name, letter in
                   zip(["a.c", "b.c", "common.h"], (b"a", b"b", b"c"))]

        def ids(rows):
            return compile_units.identifiers(step, rows, candidates=True)

        first = ids(entries)
        updated = [*entries[:2], ("common.h", 0o644, b"d" * 40, 200)]
        self.assertEqual(ids(updated), first)
        self.assertNotEqual(compile_units.identifiers(step, entries), compile_units.identifiers(step, updated))
        changed = ids([("a.c", 0o644, b"e" * 40, 100), *entries[1:]])
        self.assertNotEqual(first[0], changed[0])
        self.assertEqual(first[1], changed[1])
        changed = ids([*entries[:2], ("common.h", 0o755, b"c" * 40, 100)])
        self.assertFalse(set(first) & set(changed))

    @unittest.skipUnless(sys.platform == "linux", "Linux tool check")
    def test_missing_tool_and_recheck_use_the_same_fixed_binary(self):
        step = build()
        suite = dict(argv=["/artifact"], name="check", seconds=1, memoryMiB=64, paths=["src/"])

        def absent(path):
            if path == Path(sandbox.CCACHE):
                raise FileNotFoundError()
            return "a" * 64

        with tempfile.TemporaryDirectory() as work, patch.object(sandbox, "_binary", side_effect=absent):
            root = Path(work).resolve()
            recipe = root / "recipe.json"
            raw = runner.canonical(dict(version=1, build=step, suites=[suite], cacheSeconds=0))
            recipe.write_bytes(raw)
            recipe.chmod(0o600)
            report = tools.check(recipe, _sha(raw))
            check = tools.prepare_recheck(recipe, report, root=root / "operator")
            self.assertEqual(report["issues"], check()["issues"])
            self.assertEqual([(i["name"], i["steps"]) for i in report["issues"]], [("ccache", [0])])
            self.assertEqual(sandbox.toolchain([step, suite])["missing"], ["ccache"])
            del step["units"]["backend"]
            self.assertFalse(sandbox.toolchain([step, suite])["missing"])
            self.assertNotIn("ccache", sandbox.toolchain([step, suite])["tools"])

    def test_cache_transfer_is_one_bounded_result_and_never_a_directory(self):
        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            folder = root / "0" / "1"
            folder.mkdir(parents=True)
            (root / "ccache.conf").write_bytes(b"private")
            (folder / "stats").write_bytes(b"private")
            (folder / ("a" * 31 + "M")).write_bytes(b"manifest")
            self.assertEqual(sandbox._new_entry(root), b"")
            key = "a" * 38
            result = folder / key
            result.write_bytes(b"entry")
            packet = sandbox._new_entry(root)
            self.assertEqual(sandbox._entry(packet), ("01" + key, b"entry"))
            for bad in (b"../x\nbad", b"ccache.conf\nbad", b"aa" + b"x" * 31 + b"M\nbad",
                        b"a" * 40 + b"\n", packet + b"b" * sandbox.MAX_OBJECT):
                with self.assertRaises(ValueError):
                    sandbox._entry(bad)
            result.unlink()
            result.symlink_to(folder / "stats")
            with self.assertRaises(OSError):
                sandbox._new_entry(root)

    def test_no_wrapper_visible_in_link_test_or_probe(self):
        platform = dict(runtime={}, tools={"g++": "x", "ccache": "y", "python3": "z"})
        for source, artifact in ((None, None), ("/source", None), ("/source", "/program")):
            self.assertNotIn(sandbox.CCACHE, sandbox._command(platform, source, artifact))
        command = sandbox._command(platform, "/source", None, ccache=True)
        i = command.index(sandbox.CCACHE)
        self.assertEqual(command[i - 1:i + 2], ["--ro-bind", sandbox.CCACHE, sandbox.CCACHE])
        self.assertIn("--unshare-all", command)
        self.assertIn("--clearenv", command)
        self.assertNotIn("--bind", command)

    @unittest.skipUnless(sys.platform == "linux", "Linux compiler sandbox")
    def test_wrapper_cannot_launch_another_tool_or_accept_extra_flags(self):
        argv, output = compile_units._compile(build(), 0)
        platform = dict(missing=[], tools={"ccache": "x", "g++": "x", "python3": "x"})
        with patch.object(sandbox, "_command", side_effect=AssertionError):
            for args in ([argv[0], "/usr/bin/python3", *argv[2:]], argv + ["-v"],
                         [*argv[:4], "@options", *argv[5:]]):
                step = dict(argv=args, output=output, seconds=5, memoryMiB=128, ccache=b"")
                with self.assertRaisesRegex(ReviewError, "invalid_ccache_request"):
                    sandbox.execute(platform, "/src", step)


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                     and all(Path("/usr/bin", name).is_file() for name in ("git", "g++")),
                     "Linux, Git, g++ and opted-in Bubblewrap required")
class LinkedWorktrees(unittest.TestCase):
    def prepare(self, *, ccache=True):
        if ccache:
            try:
                sandbox._binary(Path(sandbox.CCACHE))
            except FileNotFoundError:
                self.skipTest("system ccache required")
        case = self.case = test_runner.Runner()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.step = case.spec["build"] = build()
        if not ccache:
            del self.step["units"]["backend"]
        for suite in case.spec["suites"]:
            suite.update(argv=["/artifact"], stdoutSha256=_sha(b"ok\n"))
        base = case.head
        (case.repo / "src/main.cpp").write_text(r"""
#include <cstdio>
#include <cstdlib>
#if __has_include("/src/src/value.cc") || __has_include("/src/src/private.h")
#error unexpected source
#endif
int answer();
int main() {
    if (getenv("CCACHE_DIR") || fopen("/usr/bin/ccache", "r") || fopen("/tmp/ccache", "r")) return 1;
    if (answer() < 42) return 2;
    puts("ok");
}
""")
        (case.repo / "src/value.cc").write_text('#include "src/detail.hpp"\nint answer() { return VALUE; }\n')
        (case.repo / "src/detail.hpp").write_text("#define VALUE 42\n")
        (case.repo / "src/private.h").write_text("#error outside projection\n")
        case.commit()
        self.job = replace(case.job, base=base, head=case.head)
        self.pin(case.repo)

    def pin(self, checkout):
        # Always compare with a fresh, independent compile without the wrapper.
        spec = dict(self.step["units"])
        spec.pop("backend", None)
        for name in spec["sources"] + spec["headers"]:
            (checkout / name).chmod(0o644)
        plain = dict(self.step, units=spec)
        platform = sandbox.toolchain([plain])

        def invoke(tree, step, deadline):
            return sandbox.execute(platform, tree, step, deadline=deadline)

        result, raw, objects = compile_units.build(plain, checkout, {}, invoke)
        self.assertEqual(result["state"], "passed", result)
        self.step["sha256"] = _sha(raw)
        self.case.save()
        return [_sha(objects[i]) for i in range(len(objects))]

    def linked(self, name, content):
        other = self.case.root.parent / "linked"
        runner.git(self.job.repo, "worktree", "add", "--detach", str(other), self.job.head)
        (other / name).write_text(content)
        runner.git(other, "commit", "-am", "Change one input")
        head = runner.git(other, "rev-parse", "HEAD").decode().strip()
        job = replace(self.job, repo=other, head=head, base=self.job.head, ticket=self.case.next_gate(2))
        return job, self.pin(other)

    def run_job(self, job, expected, *, fail=False):
        proposal = self.case.plan(job)
        self.assertEqual(list(map(bool, proposal["scope"]["objectReuse"])), expected)
        with patch.object(sandbox, "execute", wraps=sandbox.execute) as commands:
            result = self.case.execute(job, proposal)
        steps = [c.args[2] for c in commands.call_args_list if len(c.args) > 2]
        self.assertEqual(result["status"], "applied")
        receipt = result["receipt"]
        self.assertEqual(receipt["verdict"], "fail" if fail else "pass", receipt)
        if not fail:
            self.assertEqual(receipt["artifactSha256"], self.step["sha256"])
        calls = [s["argv"][0] for s in steps]
        expected_compile = ([sandbox.CCACHE] * 2 if "backend" in self.step["units"]
                            else ["/usr/bin/g++"] * expected.count(False))
        suites = [] if fail else ["/artifact"] * (2 if job.full else 1)
        self.assertEqual(calls, expected_compile + ["/usr/bin/g++"] + suites)
        return result

    def test_plain_cpp_reuses_an_object_without_ccache(self):
        self.prepare(ccache=False)
        first = self.run_job(self.job, [False, False])
        job, objects = self.linked("src/value.cc", "int answer() { return 43; }\n")
        second = self.run_job(job, [True, False])
        self.assertEqual(second["receipt"]["objects"], objects)
        self.assertEqual(first["receipt"]["objects"][0], objects[0])
        self.assertNotIn("ccacheHits", second["receipt"])

    def test_real_ccache_header_edit_hit_and_miss_relink_retest_and_fresh(self):
        self.prepare()
        private = self.case.root.parent / "unused-cache"
        private.mkdir()
        with patch.dict(os.environ, CCACHE_DIR=str(private), CCACHE_DISABLE="1",
                        CCACHE_CONFIGPATH="/invalid", CCACHE_PREFIX="/invalid"):
            first = self.run_job(self.job, [False, False])
        self.assertFalse(list(private.iterdir()))
        self.assertEqual(first["receipt"]["ccacheHits"], [False, False])
        self.assertTrue(all(first["receipt"]["ccacheEntries"]))
        job, objects = self.linked("src/detail.hpp", "#define VALUE 43\n")
        second = self.run_job(job, [True, True])
        self.assertNotEqual(first["scope"]["source"]["checkout"], second["scope"]["source"]["checkout"])
        self.assertEqual(first["scope"]["ccacheInputs"], second["scope"]["ccacheInputs"])
        for old, new in zip(first["scope"]["objectInputs"], second["scope"]["objectInputs"]):
            self.assertNotEqual(old, new)
        self.assertEqual(second["receipt"]["objects"], objects)
        self.assertEqual(second["receipt"]["ccacheHits"], [True, False])
        self.assertEqual(second["receipt"]["ccacheEntries"], [None, None])
        self.assertEqual(runner.diagnostics(self.case.root, job.ticket)["ccacheHits"], [True, False])
        with self.case.host._lock():
            view = measurements.inspect(self.case.host)
        self.assertEqual([row["reusedObjects"] for row in view["items"]], [1, 0])
        full = replace(job, base=None, full=True, ticket=self.case.next_gate(3))
        third = self.run_job(full, [False, False])
        self.assertEqual(third["receipt"]["ccacheHits"], [False, False])
        self.assertEqual(third["receipt"]["objects"], objects)
        self.assertEqual(runner.clear_build_cache(self.case.host), {"cleared": 2})
        self.assertEqual(runner.status(self.case.root, job.ticket), second)

    def test_compiler_warning_prevents_only_that_unit_from_seeding_a_cache_entry(self):
        self.prepare()
        self.run_job(self.job, [False, False])
        job, objects = self.linked("src/detail.hpp", "#warning Check value\n#define VALUE 43\n")
        result = self.run_job(job, [True, True])
        self.assertEqual(result["receipt"]["objects"], objects)
        self.assertEqual(result["receipt"]["ccacheHits"], [True, False])
        self.assertFalse(result["receipt"]["ccacheEntries"][1])

    def test_real_ccache_tool_change_bad_entry_and_final_pin(self):
        self.prepare()
        self.run_job(self.job, [False, False])
        job = replace(self.job, ticket=self.case.next_gate(2))
        platform = sandbox.toolchain([self.step])
        platform["tools"]["ccache"] = "0" * 64
        with patch.object(sandbox, "toolchain", return_value=platform):
            self.assertEqual(self.case.plan(job)["scope"]["objectReuse"], [None, None])
        db = self.case.host.db
        with db:
            db.execute("SAVEPOINT damage")
            db.execute("UPDATE whitewh_objects SET object=?", (b"bad",))
            with self.assertRaisesRegex(ReviewError, "corrupt_object"):
                self.case.plan(job)
            db.execute("ROLLBACK TO damage")
        self.step["sha256"] = "0" * 64
        self.case.save()
        failed = self.run_job(job, [True, True], fail=True)
        self.assertEqual(failed["receipt"]["ccacheHits"], [True, True])
        self.assertEqual(failed["receipt"]["steps"][0]["state"], "wrong_artifact")

    def test_a_hit_must_restore_the_approved_object_before_linking(self):
        self.prepare()
        self.run_job(self.job, [False, False])
        job = replace(self.job, ticket=self.case.next_gate(2))
        original = sandbox.execute

        def altered(*args, **kwargs):
            if len(args) < 3:
                return original(*args, **kwargs)
            row, raw = original(*args, **kwargs)
            self.assertTrue(row["ccacheHit"])
            return row, raw + b"unexpected"

        with patch.object(sandbox, "execute", side_effect=altered) as calls, \
                self.assertRaisesRegex(ReviewError, "changed_cached_object"):
            self.case.execute(job)
        self.assertEqual(calls.call_count, 2)
        self.assertEqual(runner.status(self.case.root, job.ticket)["status"], "unconfirmed")


if __name__ == "__main__":
    unittest.main()
