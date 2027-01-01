"""Compiler projections from private synthetic inputs. All native tools run inside Bubblewrap."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import compile_units as units
import runner_sandbox as sandbox
from source_archive import ReviewError, _sha


class CompileUnits(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tree = Path(tmp.name).resolve() / "source"
        self.tree.mkdir()
        (self.tree / "src").mkdir()
        (self.tree / "inc").mkdir()
        self.step = dict(argv=["/usr/bin/cc"], seconds=15, memoryMiB=512, output="program", sha256="0" * 64,
                         units=dict(sources=["src/main.c", "value.c"], headers=["inc/answer.h"], cacheSeconds=900))
        self.write("src/main.c", b"""#include "inc/answer.h"
#include <stdio.h>
#if __has_include("/src/value.c") || __has_include("/src/private.h")
#error unexpected input
#endif
int main(void) { printf("%d\\n", answer()); return 0; }
""")
        self.write("value.c", b'#include "inc/answer.h"\nint answer(void) { return 42; }\n')
        self.write("inc/answer.h", b"int answer(void);\n")
        self.write("private.h", b"#error not an approved header\n")
        self.calls = []

    def write(self, name, content):
        path = self.tree / name
        path.write_bytes(content)
        path.chmod(0o644)

    def test_strict_recipe_and_limits(self):
        self.assertIsNone(units.validate(self.step))
        self.assertIsNone(units.validate(dict(self.step, argv=["/usr/bin/gcc"])))
        for changes in (dict(argv=["/usr/bin/python3"]), dict(argv=["/usr/bin/cc", "-I."]),
                        dict(output="../x"), dict(sha256="invalid"), dict(retries=1)):
            with self.assertRaises(ReviewError):
                units.validate(dict(self.step, **changes))
        for changes in (dict(sources=["a.c"]), dict(sources=["a.c", "A.c"]), dict(sources=["a.c", "a.c"]),
                        dict(sources=[f"{n}.c" for n in range(9)]), dict(headers=["a.h", "a.h"]),
                        dict(headers=[f"{n}.h" for n in range(65)]), dict(headers=None), dict(flags=[]),
                        dict(cacheSeconds=True), dict(cacheSeconds=0), dict(cacheSeconds=86401)):
            with self.assertRaises(ReviewError):
                units.validate(dict(self.step, units=dict(self.step["units"], **changes)))
        for path in ("../a.c", "/a.c", "s//a.c", "a.c/x.c", ".git/a.c", "-a.c", "@a.c",
                     "a.h", "x\\a.c", "a" * 255 + ".c", "a\x00.c", None):
            with self.subTest(path=path), self.assertRaises(ReviewError):
                units.validate(dict(self.step, units=dict(self.step["units"], sources=["a.c", path])))

    def test_hash_covers_only_visible_inputs_and_compile_contract(self):
        for width in (40, 64):
            values = [("src/main.c", 0o644, b"a" * width, 10), ("value.c", 0o644, b"b" * width, 12),
                      ("inc/answer.h", 0o644, b"c" * width, 2), ("private.h", 0o644, b"d" * width, 26)]

            def ids(rows, **changes):
                return units.identifiers(dict(self.step, **changes), rows)

            first = ids(values)
            self.assertEqual(len(set(first)), 2)
            self.assertEqual(first, ids(reversed(values[:-1]), sha256="7" * 64))
            self.assertNotEqual(first, ids(values, argv=["/usr/bin/gcc"]))
            reverse = dict(self.step["units"], sources=["value.c", "src/main.c"])
            self.assertNotEqual(first[::-1], ids(values, units=reverse))
            for index in (0, 1, 2):
                for field, value in ((1, 0o755), (2, b"e" * width), (3, 39)):
                    changed = [list(row) for row in values]
                    changed[index][field] = value
                    same = [a == b for a, b in zip(first, ids(changed))]
                    self.assertEqual(same, [index == 1, index == 0])
            for change in (values[:2], values + [values[0]], values[1:] + [("src/main.c", 0o777, b"a"*width, 12)],
                           values[1:] + [("src/main.c", 0o644, b"a"*width, units.MAX_INPUT)]):
                with self.assertRaises(ReviewError):
                    ids(change)

    def inspect(self, folder, step, deadline):
        self.assertNotEqual(folder, self.tree)
        self.assertEqual(set(step), {"argv", "seconds", "output", "memoryMiB"})
        names = {path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()}
        if "-c" in step["argv"]:
            name = step["argv"][3].removeprefix("/src/")
            self.assertEqual(names, {name, "inc/answer.h"})
            self.assertEqual((folder / name).read_bytes(), (self.tree / name).read_bytes())
        else:
            self.assertEqual(names, {"unit0.o", "unit1.o"})
            self.assertEqual(step["argv"], ["/usr/bin/cc", "/src/unit0.o", "/src/unit1.o", "-o", "/tmp/program"])
        self.assertTrue(all(path.stat().st_mtime == 1 for path in folder.rglob("*")))
        self.calls.append((folder, step["output"], deadline))

    def test_single_deadline_ordered_link_and_disposable_projections(self):
        seconds = [10.0]

        def fake(folder, step, deadline):
            self.inspect(folder, step, deadline)
            seconds[0] += 0.5
            if step["output"] == "program":
                self.assertEqual((folder / "unit1.o").read_bytes(), b"cached")
            return dict(state="passed", exit=0, durationMs=1), b"made"

        with patch.object(units, "time") as clock:
            clock.monotonic.side_effect = lambda: seconds[0]
            row, program, objects = units.build(self.step, self.tree, {1: b"cached"}, fake)
            self.assertEqual(row["durationMs"], 1000)
            self.assertEqual((program, objects), (b"made", {0: b"made", 1: b"cached"}))
            self.assertEqual([(n, end) for _, n, end in self.calls], [("unit0.o", 25), ("program", 25)])
            self.assertFalse(any(folder.exists() for folder, *_ in self.calls))
            self.calls.clear()
            row, program, objects = units.build(dict(self.step, seconds=1), self.tree, {}, fake)
            self.assertEqual((row["state"], program, objects), ("timeout", b"", {}))
            self.assertEqual([n for _, n, _ in self.calls], ["unit0.o", "unit1.o"])

    def test_changed_files_unsafe_inputs_and_failed_links_publish_nothing(self):
        def mutate(folder, step, deadline):
            (folder / "extra").touch()
            return dict(state="passed"), b"new"

        with self.assertRaisesRegex(ReviewError, "changed_projection"):
            units.build(self.step, self.tree, {}, mutate)
        failed = lambda *_: (dict(state="failed", exit=1), b"ignore")
        row, raw, objects = units.build(self.step, self.tree, {0: b"a", 1: b"b"}, failed)
        self.assertEqual((row["state"], raw, objects), ("failed", b"", {}))
        self.assertNotIn("ignore", json.dumps(row))
        big = b"o" * (units.MAX_OBJECT + 1)
        row, raw, objects = units.build(self.step, self.tree, {}, lambda *_: (dict(state="passed"), big))
        self.assertEqual((row["state"], raw, objects), ("invalid_artifact", b"", {}))
        for cache in ({True: b"x"}, {2: b"x"}, {0: b""}, {0: big}, {0: "bad"}):
            with self.assertRaises(ReviewError):
                units.build(self.step, self.tree, cache, self.fail)
        (self.tree / "inc").rename(self.tree / "other")
        (self.tree / "inc").symlink_to("other")
        with self.assertRaises(ReviewError):
            units.build(self.step, self.tree, {}, self.fail)

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1"
                         and Path("/usr/bin/cc").is_file(), "Linux C compiler and opted-in Bubblewrap")
    def test_real_partial_reuse_matches_fresh_build_and_missing_inputs_fail(self):
        platform = sandbox.toolchain([self.step])
        artifact = self.tree.parent / "result"

        def invoke(folder, step, deadline):
            self.inspect(folder, step, deadline)
            return sandbox.execute(platform, folder, step, deadline=deadline)

        def compile_and_test(cache, expected, operations):
            self.calls.clear()
            row, raw, objects = units.build(self.step, self.tree, cache, invoke)
            self.assertEqual(row["state"], "passed", row)
            self.assertEqual([name for _, name, _ in self.calls], operations)
            artifact.write_bytes(raw)
            artifact.chmod(0o700)
            suite = dict(argv=["/artifact"], seconds=5, memoryMiB=128, stdoutSha256=_sha(expected))
            result, _ = sandbox.execute(platform, self.tree, suite, artifact)
            self.assertEqual(result["state"], "passed", result)
            return raw, objects

        all_steps = ["unit0.o", "unit1.o", "program"]
        original, objects = compile_and_test({}, b"42\n", all_steps)
        self.write("value.c", b"int answer(void) { return 43; }\n")
        changed, new = compile_and_test({0: objects[0]}, b"43\n", ["unit1.o", "program"])
        self.assertNotEqual(original, changed)
        self.assertEqual((changed, new), compile_and_test({}, b"43\n", all_steps))
        self.assertEqual((changed, new), compile_and_test(new, b"43\n", ["program"]))
        self.write("value.c", b'#include "private.h"\n')
        failure, raw, objects = units.build(self.step, self.tree, {0: new[0]}, invoke)
        self.assertEqual((failure["state"], raw, objects), ("failed", b"", {}))


if __name__ == "__main__":
    unittest.main()
