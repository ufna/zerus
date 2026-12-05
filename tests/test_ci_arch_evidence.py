"""Private fixtures for the passive Arch package log observer."""
from contextlib import redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from textwrap import dedent
import threading
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/ci/arch-package-evidence.py"
SPEC = importlib.util.spec_from_file_location("arch_package_evidence", SCRIPT)
ARCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ARCH)


CARGO_SIGKILL = (
    "process didn't exit successfully: `/toolchain/bin/rustc --crate-name hgs src/main.rs "
    "--test --target=x86_64-unknown-linux-gnu -C opt-level=3 -Clto=thin "
    "--emit=dep-info,link --cfg 'feature=\"fixture\"' -L /private/fixture` "
    "(signal: 9, SIGKILL: kill)\n"
)


class ArchPackageEvidence(unittest.TestCase):
    def test_selects_the_cgroup_behind_a_namespaced_mount(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mount = root / "cgroup data"
            mount.mkdir()
            (root / "cgroup").write_text("0::/\n")
            escaped = str(mount).replace(" ", r"\040")
            (root / "mountinfo").write_text(
                f"32 24 0:27 /docker/private-job {escaped} ro - cgroup2 cgroup rw\n")
            (mount / "memory.current").write_text("3145728\n")
            (mount / "memory.stat").write_text("anon_thp 0\nanon 2097152\nfile 1048576\n")
            (mount / "memory.events").write_text("max 4\noom 1\noom_kill 1\n")

            group = ARCH.cgroup_v2(root)
            self.assertEqual(group, mount)
            sample = ARCH.memory_sample(group)
            self.assertEqual(sample["memory.current"], "3145728")
            self.assertEqual(sample["memory.stat.anon"], "2097152")
            self.assertIsNone(sample["memory.peak"])
            self.assertEqual(sample["memory.events"]["oom_kill"], 1)
            (mount / "memory.stat").write_text("anon_thp 0\nanon unavailable\n")
            self.assertIsNone(ARCH.memory_sample(group)["memory.stat.anon"])
            (root / "cgroup").write_text("0::/docker/private-job/build\n")
            self.assertEqual(ARCH.cgroup_v2(root), mount / "build")
            (root / "cgroup").write_text("0::/unrelated\n")
            self.assertIsNone(ARCH.cgroup_v2(root))

    def test_attributes_the_cargo_diagnostic_without_copying_arbitrary_args(self):
        self.assertEqual(ARCH.rustc_kill(CARGO_SIGKILL), {
            "signal": 9, "test": True, "target": "x86_64-unknown-linux-gnu",
            "crate-name": "hgs", "opt-level": "3", "lto": "thin", "emit": "dep-info,link",
        })
        self.assertIsNone(ARCH.rustc_kill(CARGO_SIGKILL.replace("signal: 9", "signal: 15")))
        self.assertIsNone(ARCH.rustc_kill(CARGO_SIGKILL.replace("/bin/rustc", "/bin/ar")))

    def test_stream_samples_a_quiet_check_before_seeing_the_kill(self):
        sampled = threading.Event()
        emit = ARCH.Evidence.emit

        def notify(evidence, event, **fields):
            emit(evidence, event, **fields)
            if event == "sample" and evidence.phase == "check":
                sampled.set()

        def output():
            yield "==> Starting build()...\n"
            yield "==> Starting check()...\n"
            yield "\x1b[32m   Compiling hgs v1.58.0\x1b[0m\n"
            self.assertTrue(sampled.wait(5), "the compiler was quiet and no check sample arrived")
            yield CARGO_SIGKILL
            yield "error: A failure occurred in check().\n"

        output_log = io.StringIO()
        with (redirect_stdout(output_log), patch.object(ARCH.Evidence, "emit", notify),
              patch.object(ARCH, "SAMPLE_SECONDS", .01),
              patch.object(ARCH, "cgroup_v2", return_value=None),
              patch.object(ARCH, "kernel_oom", return_value={"status": "permission_denied"})):
            ARCH.observe_stream(output())
        lines = output_log.getvalue().splitlines()
        records = [json.loads(line.split(" ", 1)[1]) for line in lines
                   if line.startswith("ARCH_PACKAGE_EVIDENCE ")]
        self.assertEqual(records[0]["event"], "start")
        self.assertEqual(records[-1]["event"], "stream-end")
        check_sample = next(row for row in records if row["event"] == "sample" and row["phase"] == "check")
        self.assertEqual(check_sample["check_stage"], "compile")
        kill = next(row for row in records if row["event"] == "rustc-sigkill")
        self.assertEqual(kill["recent_compiles"], ["hgs 1.58.0"])
        self.assertEqual(kill["kernel"], {"status": "permission_denied"})
        self.assertIsNone(kill["cgroup"])
        self.assertLessEqual(check_sample["elapsed_s"], kill["elapsed_s"])
        self.assertIn(CARGO_SIGKILL.strip(), lines)


@unittest.skipUnless(sys.platform.startswith("linux"), "Arch workflow uses GNU utilities")
class ArchWorkflowDryCases(unittest.TestCase):
    def workflow_step(self, lane, name):
        from test_ci_security import job, steps

        checks = (ROOT / ".github/workflows/checks.yml").read_text()
        selected, = (step for step in steps(job(checks, lane)) if f"name: {name}\n" in step)
        return dedent(selected.split("        run: |\n", 1)[1])

    def test_package_output_and_exit_belong_to_the_producer(self):
        step = self.workflow_step("arch-package", "Build and check package")
        with tempfile.TemporaryDirectory(prefix="arch-observer-dry-") as tmp:
            root = Path(tmp)
            (root / "scripts/ci").mkdir(parents=True)
            (root / "bin").mkdir()
            (root / "scripts/build-arch-package.sh").write_text(
                'printf "package arguments: %s\n" "$*"\n'
                'python3 -c "print(\\"x\\" * 131072)"\n'
                'echo package-finished\nexit "$PACKAGE_RESULT"\n'
            )
            shutil.copyfile(SCRIPT.with_name("run-arch-package-observed.py"),
                            root / "scripts/ci/run-arch-package-observed.py")
            (root / "scripts/ci/arch-package-evidence.py").write_text(
                "import os, sys, time\n"
                "mode = os.environ['OBSERVER_MODE']\n"
                "if mode == 'hang': time.sleep(60)\n"
                "if mode == 'drain': sys.stdin.read()\n"
                "sys.exit(17)\n"
            )
            runuser = root / "bin/runuser"
            runuser.write_text('#!/bin/bash\nshift 3\nexec "$@"\n')
            runuser.chmod(0o755)
            for source, args in (("", "--package-only"), ("a" * 40, "--checked-source " + "a" * 40)):
                for mode, package_result in (("early", 0), ("drain", 0), ("hang", 0), ("early", 4)):
                    with self.subTest(args=args, mode=mode, package_result=package_result):
                        env = dict(os.environ, PATH=str(root / "bin") + os.pathsep + os.environ["PATH"],
                                   SOURCE_CHECK_COMMIT=source, OBSERVER_MODE=mode,
                                   PACKAGE_RESULT=str(package_result))
                        result = subprocess.run(["bash", "-c", step], cwd=root, env=env,
                                                capture_output=True, text=True, timeout=9)
                        self.assertEqual(result.returncode, package_result, result.stderr)
                        self.assertIn(f"package arguments: {args}\n", result.stdout)
                        self.assertEqual(sum(line == "x" * 131072 for line in result.stdout.splitlines()), 1)
                        self.assertIn("package-finished\n", result.stdout)
                        self.assertIn("::warning title=Arch package observer::", result.stdout)

    def test_old_source_refuses_arch_before_recording_coverage(self):
        step = self.workflow_step("source", "Record exact test commit and selected coverage")
        with tempfile.TemporaryDirectory(prefix="arch-old-layout-") as tmp:
            root = Path(tmp)
            (root / "scripts/ci").mkdir(parents=True)
            (root / "scripts/ci/select-coverage.py").write_text("print('coverage policy reached')\n")
            output = root / "out"

            def git(*args):
                return subprocess.check_output(["git", "-C", root, *args], text=True).strip()

            git("init", "-q")
            git("config", "user.name", "Fixture")
            git("config", "user.email", "fixture@example.invalid")
            git("add", "scripts")
            git("commit", "-qm", "Old layout")
            old = git("rev-parse", "HEAD")

            def resolve(run_arch):
                output.write_text("")
                env = dict(os.environ, GITHUB_OUTPUT=str(output), RUN_ARCH=run_arch)
                return subprocess.run(["bash", "-c", step], cwd=root, env=env,
                                      capture_output=True, text=True, timeout=10)

            denied = resolve("true")
            self.assertEqual(denied.returncode, 2, denied.stderr)
            self.assertIn(f"Selected source {old} predates the supported Arch recipe split", denied.stdout)
            self.assertEqual(output.read_text(), "")
            self.assertNotIn("coverage policy reached", denied.stdout)

            accepted = resolve("false")
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            self.assertEqual(output.read_text(), f"commit={old}\n")
            self.assertIn("coverage policy reached", accepted.stdout)

            for name in ("arch-recipe-tests.sh", "run-arch-package-observed.py"):
                (root / "scripts/ci" / name).touch()
            git("add", "scripts")
            git("commit", "-qm", "Arch split")
            new = git("rev-parse", "HEAD")
            accepted = resolve("true")
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            self.assertEqual(output.read_text(), f"commit={new}\n")
            self.assertIn("coverage policy reached", accepted.stdout)
