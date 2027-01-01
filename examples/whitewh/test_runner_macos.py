"""Private Apple developer toolchain fixtures. No project, SSH account or installed provider required."""

from copy import deepcopy
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import test_worker
import worker
import runner_macos as mac


BUILD = dict(argv=["/usr/bin/cc", "sum.c", "-o", "/tmp/program"], output="program", seconds=15, memoryMiB=512)
TEST = dict(name="arithmetic", paths=["sum.c"], argv=["/artifact"], seconds=5, memoryMiB=128,
            stdoutSha256=test_worker.sha(b"9455\n"))


class Restrictions(unittest.TestCase):
    @unittest.skipUnless(sys.platform in ("darwin", "linux"), "Unix process monitor")
    def test_monitor_reaps_its_sleeping_child_on_deadline_or_operator_exit(self):
        spawned = []
        popen = subprocess.Popen

        def launch(*args, **kwargs):
            child = popen(*args, **kwargs)
            spawned.append(child)
            return child

        for owner_exits in (False, True):
            owner = os.getppid()
            started = time.monotonic()
            # The operator disappears after sandbox launch. A sleeping
            # process never exhausts its CPU allowance.
            with self.subTest(owner_exits=owner_exits), patch.object(mac, "_resident", return_value=0), \
                    patch.object(subprocess, "Popen", launch), patch.object(os, "getppid", return_value=owner) as parent:
                if owner_exits:
                    parent.side_effect = [owner, owner, -1]
                with self.assertRaises(TimeoutError):
                    mac._run([sys.executable, "-ISB", "-c", "import time; time.sleep(10)"],
                             "/usr/bin", {}, TEST, bytearray(), bytearray(),
                             started + (5 if owner_exits else .2), owner)
            self.assertLess(time.monotonic() - started, 3)
            self.assertEqual(spawned[-1].returncode, -signal.SIGKILL)

    def test_committed_script_is_read_only_without_artifact_or_output(self):
        argv = ["/usr/bin/python3", "-ISB", "ready.py", "7"]
        step = dict(TEST, argv=argv)
        p = dict(missing=[], tools={"python": ["python"]}, runtime={"python": ["/runtime"]})
        tree, temp = Path("/source"), Path("/scratch")
        (command, output), = mac._commands(p, step, temp, None)
        self.assertEqual(command[1:], argv[1:])
        self.assertIsNone(output)
        profile = mac._command(p, command, tree, temp, None, output)
        self.assertFalse(any("OUTPUT" in item or "ARTIFACT" in item or "file-write" in item for item in profile))
        with patch.object(sys, "platform", "darwin"), patch.object(mac.subprocess, "Popen", side_effect=AssertionError):
            for check, artifact in ((None, None), (step, Path("/artifact")), (dict(step, output="file"), None),
                                    (BUILD, None), (TEST, None)):
                with self.assertRaisesRegex(worker.ReviewError, "invalid_macos_inputs"):
                    mac.execute(p, tree, check, artifact, check=True)

    def test_only_fixed_cc_pipeline_or_isolated_python(self):
        mac._validate(BUILD)
        mac._validate(TEST)
        mac._validate(dict(BUILD, argv=["/usr/bin/clang", "-O2", "-Wall", "src/main.c", "-o", "/tmp/program"]))
        mac._validate(dict(BUILD, argv=["/usr/bin/python3", "-ISB", "pack.py", "/tmp/program"]))
        with self.assertRaisesRegex(worker.ReviewError, "unsupported_macos_step"):
            mac._validate(dict(BUILD, argv=["/usr/bin/python3", "-ISB", "pack.py"], output="../outside"))
        for argv in (["/bin/sh"], ["/artifact"], ["/usr/bin/python3", "pack.py"],
                     ["/usr/bin/cc", "../sum.c", "-o", "/tmp/program"],
                     ["/usr/bin/cc", "sum.c", "-o", "/tmp/unapproved"],
                     ["/usr/bin/clang", "@flags", "sum.c", "-o", "/tmp/program"],
                     ["/usr/bin/cc", "a.c", "b.c", "-o", "/tmp/program"]):
            with self.subTest(argv=argv), self.assertRaisesRegex(worker.ReviewError, "unsupported_macos_step"):
                mac._validate(dict(BUILD, argv=argv))

    def test_paths_stay_out_of_policy_and_each_phase_gets_one_output(self):
        platform = dict(machine="arm64", sdkVersion="15.0",
                        tools={k: [k] for k in ("python", "clang", "ld")},
                        runtime={k: [k] for k in ("python", "toolchain", "sdk")})
        scratch = Path('/tmp/sample "quoted"')
        compile_step, link_step = mac._commands(platform, BUILD, scratch, None)
        self.assertEqual(compile_step[1], str(scratch / ".input.o"))
        self.assertEqual(link_step[1], scratch / "program")
        for argv, output in (compile_step, link_step):
            command = mac._command(platform, argv, Path("/src"), scratch, None, output)
            self.assertEqual(command[0], "/usr/bin/sandbox-exec")
            profile = command[command.index("-p") + 1]
            self.assertNotIn(str(scratch), profile)
            self.assertIn("(deny default", profile)
            self.assertIn('(import "/System/Library/Sandbox/Profiles/dyld-support.sb")', profile)
            self.assertNotIn("process-fork", profile)
            self.assertNotIn("network", profile)
            self.assertIn(f"OUTPUT={output}", command)

    @unittest.skipUnless(sys.platform == "linux", "Linux controller")
    def test_foreign_sandbox_never_falls_back_to_host_execution(self):
        with patch.object(mac.subprocess, "Popen", side_effect=AssertionError):
            with self.assertRaisesRegex(worker.ReviewError, "sandbox_unavailable"):
                mac.execute(dict(missing=[]))


@unittest.skipUnless(sys.platform == "darwin" and os.environ.get("ZERUS_TEST_MACOS_BUILD") == "1",
                     "opt in on macOS with /usr/bin/python3 and Apple developer tools")
class Native(unittest.TestCase):
    def setUp(self):
        self.f = f = test_worker.Worker()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.request.update(version=2, platform="macos", suites=["arithmetic"])
        f.data = test_worker.archive([("sum.c", b'#include <stdio.h>\nint main(void){ puts("9455"); return 0; }')])
        f.recipe.update(build=BUILD, suites=[TEST])
        f.save()

    def measure(self):
        f = self.f
        review = worker.plan(f.job)
        self.assertEqual(review["scope"]["platform"], "macos")
        result = worker.run(f.job, review["scopeSha256"])
        self.assertEqual(f.current(), result)
        return worker.verified(result, f.request, result["evidenceSha256"], worker_scope_sha256=review["scopeSha256"])

    def test_compile_link_execute_and_read_back_one_macos_receipt(self):
        receipt = self.measure()
        self.assertEqual((receipt["version"], receipt["platform"], receipt["verdict"]), (2, "macos", "pass"))
        self.assertEqual(receipt["steps"][-1]["stdoutSha256"], TEST["stdoutSha256"])
        with self.assertRaisesRegex(worker.ReviewError, "already_reserved"):
            worker.run(self.f.job, receipt["workerScopeSha256"])

    def test_wrong_platform_or_failed_probe_leaves_no_admission(self):
        f = self.f
        for version in (1, 2):
            request = dict(f.request, version=version, platform="linux")
            if version == 1:
                del request["platform"]
            test_worker.private(f.job.request, worker.canonical(request))
            with self.assertRaisesRegex(worker.ReviewError, "wrong_worker_platform"):
                worker.plan(f.job)
        f.save()
        with patch.object(mac, "PROBE", "raise SystemExit(2)"), self.assertRaisesRegex(
                worker.ReviewError, "sandbox_unavailable"):
            self.measure()
        self.assertEqual(f.current(), dict(status="missing"))

    def test_python_steps_can_only_write_the_build_output(self):
        f = self.f
        f.data = test_worker.archive([("pack.py", b"""
import os, sys
from pathlib import Path
assert 'FIXTURE_SECRET' not in os.environ
assert Path('pack.py').is_file()
out = Path(sys.argv[1])
for path in [Path('pack.py'), out.parent / 'extra', out.parent / 'home']:
    try:
        path.write_text('denied')
    except PermissionError:
        pass
    else:
        raise AssertionError
out.write_bytes(b'approved')
"""), ("verify.py", b"""
from pathlib import Path
import sys
artifact = Path(sys.argv[1])
assert artifact.read_bytes() == b'approved'
try:
    artifact.write_text('replaced')
except PermissionError:
    print('9455')
else:
    raise AssertionError
""")])
        f.recipe.update(build=dict(BUILD, argv=["/usr/bin/python3", "-ISB", "pack.py", "/tmp/program"]),
                        suites=[dict(TEST, argv=["/usr/bin/python3", "-ISB", "verify.py", "/artifact"])])
        f.save()
        with patch.dict(os.environ, FIXTURE_SECRET="never forward"):
            receipt = self.measure()
        self.assertEqual(receipt["verdict"], "pass")
        self.assertEqual(receipt["artifactSha256"], test_worker.sha(b"approved"))

    def test_stream_memory_wall_time_and_output_pin(self):
        f = self.f
        ordinary = dict(TEST, argv=["/usr/bin/python3", "-ISB", "-c", "print(1)"])
        platform = mac.toolchain([ordinary])
        source = f.job.root.parent / "source"
        source.mkdir(mode=0o700)
        artifact = source.parent / "artifact"
        artifact.write_bytes(b"x")
        for state, code in (("output_limit", "print('x' * 1100000)"),
                            ("timeout", "import time; time.sleep(3)"),
                            ("crashed", "a=bytearray(96*1024*1024)"),
                            ("wrong_output", "print(1)")):
            step = deepcopy(ordinary)
            step.update(seconds=1, memoryMiB=64)
            step["argv"][-1] = code
            with self.subTest(state=state):
                row, output = mac.execute(platform, source, step, artifact)
                self.assertEqual((row["state"], output), (state, b""))


if __name__ == "__main__":
    unittest.main()
