"""Portable pair publication, directory rollback and refusal before activation."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import windows_portable_pair as pair


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return sha(path)


def inventory(directory):
    return {p.relative_to(directory).as_posix(): sha(p) for p in directory.rglob("*") if p.is_file()}


class PortablePair(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        home = self.home = Path(temporary.name).resolve()
        self.old = home / "Programs" / "Zerus-old"
        self.current = home / "Programs" / "Zerus"
        self.new = home / "candidate"
        self.destination = home / "Programs" / "Zerus-Dev-15"
        self.backup = home / "Programs" / "Zerus-Before-15"
        self.manifest = home / "request.json"
        files = pair.RUNTIME | pair.OPTIONAL
        old = {name: write(self.old / name, f"old {name}".encode()) for name in files}
        metadata = {"product": "Zerus", "platform": "Windows", "architecture": "x86_64",
                    "desktop": "tauri", "cli_version": "1.2.3"}
        write(self.old / "build-info.json", json.dumps(metadata).encode())
        new = {name: write(self.new / name, f"new {name}".encode()) for name in pair.PAIR}
        pins = {name: {"sha256": write(self.old / name, name.encode())} for name in ("conpty.dll", "OpenConsole.exe")}
        write(home / "packaging/windows/conpty.json", json.dumps({"files": pins}).encode())
        self.review = {"old": old, "new": new, "cli_version": "1.2.3", "dev_build_number": 15, "source_commit": "a" * 40}
        self.info = {"sourceDirty": False, "sourceCommit": "a" * 40, "version": "0.4.0",
                     "devBuildNumber": 15, "versionName": "0.5.0-dev.15"}
        self.digest = write(self.manifest, json.dumps(self.review).encode())
        self.original = inventory(self.old)
        shutil.copytree(self.old, self.current)
        write(self.current / "hgs.exe", b"earlier")
        write(self.current / "licenses/vendor/a.txt", b"license")
        self.before = inventory(self.current)
        promote = home / "promote.json"
        self.promotion = (promote, write(promote, json.dumps(self.before).encode()))

        def start(mock):
            self.addCleanup(mock.stop)
            return mock.start()

        start(patch.object(pair, "ROOT", home))
        start(patch.object(pair, "programs", return_value=self.current.parent))
        self.idle = start(patch.object(pair, "idle"))
        self.probe = start(patch.object(pair.subprocess, "check_output", side_effect=self.report))

    def report(self, command, *, env, cwd, stdin, **kwargs):
        executable, flag = command
        self.assertEqual(stdin, subprocess.DEVNULL)
        self.assertNotIn("ZERUS_CLIENT_HGS", env)
        self.assertEqual(Path(env["HOME"]).parent, cwd)
        self.assertEqual(executable.parent, cwd / "payload")
        self.assertEqual(sha(executable), self.review["new"][executable.name])
        if executable.name == "hgs.exe":
            self.assertEqual(flag, "--version")
            return "hgs 1.2.3"
        self.assertEqual((executable.name, flag), ("hgs-tray.exe", "--build-info"))
        return json.dumps(self.info)

    def install(self, promotion=None):
        return pair.install(self.old, self.new, self.manifest, self.digest, promotion)

    def untouched(self):
        self.assertEqual(inventory(self.old), self.original)
        self.assertEqual(inventory(self.current), self.before)
        self.assertFalse(self.backup.exists())
        self.assertFalse(self.destination.exists())
        self.assertFalse(list(self.current.parent.glob(".zerus-pair-*")))

    def installed(self, root):
        metadata = pair.portable_identity(root)
        self.assertEqual(metadata["dev_build_number"], 15)
        self.assertEqual(metadata["source_commit"], self.review["source_commit"])
        self.assertEqual(metadata["version_name"], self.info["versionName"])
        expected = {**self.original, **self.review["new"]}
        expected["build-info.json"] = sha(root / "build-info.json")
        self.assertEqual(inventory(root), expected)

    def test_only_the_new_side_by_side_pair_is_published(self):
        self.assertEqual(self.install(), self.destination)
        self.installed(self.destination)
        self.assertEqual(self.probe.call_count, 2)
        self.idle.assert_not_called()
        self.assertEqual(inventory(self.old), self.original)
        self.assertEqual(inventory(self.current), self.before)
        with self.assertRaises(ValueError):
            self.install()

    def test_the_manifest_and_the_two_exact_candidates_are_required_before_execution(self):
        with self.assertRaises(ValueError):
            pair.install(self.old, self.new, self.manifest, "0" * 64)
        for directory, name in [(self.old, "hgs-tray.exe"), (self.old, "msvcp140.dll"),
                                (self.old, "OpenConsole.exe"), (self.new, "hgs.exe"),
                                (self.new, "hgs-tray.exe")]:
            path = directory / name
            before = path.read_bytes()
            path.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                self.install()
            path.write_bytes(before)
        write(self.new / "foreign.dll", b"foreign")
        with self.assertRaises(ValueError):
            self.install()
        self.probe.assert_not_called()
        self.untouched()

    def test_unrecognized_review_fields_and_paths_stay_out(self):
        for change in ({"new": {**self.review["new"], "../escape": "b" * 64}},
                       {"old": {**self.review["old"], "other.dll": "b" * 64}},
                       {"source_commit": "invalid"}, {"dev_build_number": True}, {"cli_version": "2.0.0"}):
            self.digest = write(self.manifest, json.dumps({**self.review, **change}).encode())
            with self.assertRaises(ValueError):
                self.install()
        self.probe.assert_not_called()
        self.untouched()

    def test_executable_aliases_refused(self):
        path = self.new / "hgs.exe"
        os.link(path, self.home / "extra")
        with self.assertRaises(ValueError):
            self.install()
        self.probe.assert_not_called()
        self.untouched()

    def test_stale_source_or_cli_identity_prevents_promotion(self):
        original = self.info
        for change in ({"sourceDirty": True}, {"sourceCommit": "b" * 40},
                       {"versionName": "1.0.0"}, {"devBuildNumber": 17}):
            self.info = {**original, **change}
            with self.assertRaises(ValueError):
                self.install(self.promotion)
        self.probe.side_effect = lambda *a, **k: "hgs 1.1.1"
        with self.assertRaises(ValueError):
            self.install(self.promotion)
        self.untouched()

    def test_promotion_retains_every_file_and_both_builds(self):
        self.assertEqual(self.install(self.promotion), self.current)
        self.installed(self.current)
        self.assertEqual(inventory(self.backup), self.before)
        self.assertEqual(inventory(self.old), self.original)
        self.assertFalse(self.destination.exists())
        with self.assertRaises(ValueError):
            self.install(self.promotion)
        self.assertEqual(inventory(self.backup), self.before)

    def test_inventory_must_cover_the_actual_original_and_never_admit_inno(self):
        manifest, digest = self.promotion
        for file in ("installation.json", "uninstall/payload.txt", "foreign.exe"):
            path = self.current / file
            write(path, b"foreign")
            with self.assertRaises(ValueError):
                self.install((manifest, write(manifest, json.dumps(inventory(self.current)).encode())))
            path.unlink()
            if path.parent != self.current:
                path.parent.rmdir()
        self.assertEqual(write(manifest, json.dumps(self.before).encode()), digest)
        for path in (self.current / "hgs-tray.exe", self.current / "licenses/vendor/a.txt"):
            old = path.read_bytes()
            path.write_bytes(b"changed after review")
            with self.assertRaises(ValueError):
                self.install(self.promotion)
            path.write_bytes(old)
        self.untouched()

    def test_busy_or_racing_launch_leaves_the_original_in_place(self):
        for on_backup in (False, True):
            def check(path):
                if path.parent == (self.backup if on_backup else self.current) and path.name == "hgs-tray.exe":
                    raise PermissionError("busy")
            self.idle.side_effect = check
            with self.assertRaises(PermissionError):
                self.install(self.promotion)
            self.untouched()

    def test_failed_directory_publish_rolls_back(self):
        rename = Path.rename

        def fail(path, target):
            if path.name == "payload":
                raise OSError("publish failed")
            return rename(path, target)

        with patch.object(Path, "rename", fail), self.assertRaisesRegex(OSError, "publish failed"):
            self.install(self.promotion)
        self.untouched()

    def test_change_during_loader_checks_never_reaches_the_final_directory(self):
        def altered(command, **kwargs):
            output = self.report(command, **kwargs)
            if command[-1] == "--build-info":
                (command[0].parent / "msvcp140.dll").write_bytes(b"replaced")
            return output

        self.probe.side_effect = altered
        with self.assertRaisesRegex(ValueError, "Unexpected bytes"):
            self.install(self.promotion)
        self.untouched()

    def test_another_installer_cannot_be_overwritten_even_by_rollback(self):
        def race(path):
            if path.parent == self.backup:
                write(self.current / "foreign", b"other")

        self.idle.side_effect = race
        with self.assertRaisesRegex(ValueError, "Original retained"):
            self.install(self.promotion)
        self.assertEqual(inventory(self.backup), self.before)
        self.assertEqual(inventory(self.old), self.original)
        self.assertEqual((self.current / "foreign").read_bytes(), b"other")


@unittest.skipUnless(os.name == "nt", "Windows image loading")
class BusyImage(unittest.TestCase):
    def test_no_write_open_on_an_executing_image(self):
        with tempfile.TemporaryDirectory() as work:
            app = Path(work) / "hgs-tray.exe"
            shutil.copyfile(Path(os.environ["SYSTEMROOT"]) / "System32/cmd.exe", app)
            pair.idle(app)
            with subprocess.Popen([app, "/D", "/Q"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) as child:
                try:
                    self.assertIsNone(child.poll())
                    with self.assertRaises(OSError):
                        pair.idle(app)
                    self.assertIsNone(child.poll())
                finally:
                    child.communicate(b"exit\r\n", timeout=10)
            pair.idle(app)


if __name__ == "__main__":
    unittest.main()
