#!/usr/bin/env python3
"""Exercise a fresh local Windows profile using only a portable build and a fake agent.

Run outside a restrictive job as the intended Windows user. No peers, installed
provider, desktop service, network, registry changes or login are needed.
See docs/platform-parity.md for the PowerShell invocation and coverage limits.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
import uuid

HERE = Path(__file__).resolve().parent
PROJECT = "project"
DATA = b"standalone\n" * 14000


def isolated_environment(home, tools, temp):
    env = {k: v for k, v in os.environ.items() if k.upper() in {
        "SYSTEMROOT", "WINDIR", "COMSPEC", "SYSTEMDRIVE", "PATHEXT", "OS",
        "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS",
    }}
    system = Path(env["SYSTEMROOT"])
    env.update(PATH=os.pathsep.join(map(str, (tools, system / "System32", system))),
               HOME=str(home), USERPROFILE=str(home), HOMEDRIVE=home.drive,
               HOMEPATH=str(home)[len(home.drive):], COMPUTERNAME="standalone")
    for key, path in {"APPDATA": home / "AppData/Roaming", "LOCALAPPDATA": home / "AppData/Local",
                      "TEMP": temp, "TMP": temp}.items():
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    return env


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def check_pair(folder):
    pins = json.loads((HERE.parent / "packaging/windows/conpty.json").read_text())["files"]
    for name in ("conpty.dll", "OpenConsole.exe"):
        if digest(folder / name) != pins[name]["sha256"]:
            raise ValueError(f"{name} does not match the repository pin")


def qualify(args):
    # The existing host fixtures resolve these two test programs at import.
    os.environ.update(HGS_TEST_BIN=str(args.portable / "hgs.exe"),
                      HGS_TEST_FAKE_AGENT=str(args.fake_agent))
    sys.path.insert(0, str(HERE))
    from test_windows_host import HGS, HIDDEN, HostCase
    from test_windows_lifecycle import Supervisor, image_of, read_events

    class Standalone(Supervisor):
        def setUp(self):
            # Keep birth-checked cleanup and real ConPTY helpers. Start one
            # step earlier than LifecycleCase, before enabling local sessions.
            self.staging_checked = False
            HostCase.setUp(self)
            self.program = HGS
            self.cli = self.home / ".local/bin/hgs.exe"
            self.project = self.work / PROJECT
            self.project.mkdir()
            self.bin = self.root / "agent"
            self.bin.mkdir()
            self.env = isolated_environment(self.home, self.bin, self.root / "tmp")
            self.assertFalse(any(k.startswith("HGS_") for k in self.env))
            self.assertNotIn("SSH_CONNECTION", self.env)
            self.assertFalse(self.cli.exists())
            self.assertFalse((self.home / ".config").exists())
            self.assertFalse((self.home / ".local").exists())

        def stop_host(self):
            # HostCase registers cleanup before the private paths are checked.
            if self.staging_checked:
                super().stop_host()

        def command(self, *args, data=None, program=None, timeout=60, env=None):
            return subprocess.run([program or self.program, *args], env=env or self.env, cwd=self.work,
                                  input=json.dumps(data) if data is not None else "",
                                  capture_output=True, timeout=timeout, encoding="utf-8", errors="replace",
                                  creationflags=HIDDEN)

        def run_hgs(self, *args, timeout=60):
            return self.command("__host", *args, timeout=timeout)

        def hgs(self, *args, rc=0, env=None):
            result = self.command(*args, env=env)
            self.assertEqual(result.returncode, rc, f"{args[:2]} failed: {result.stderr[:512]}")
            return result

        def value(self, *args, **kwargs):
            result = self.command(*args, **kwargs)
            self.assertEqual(result.returncode, 0, f"{args[:2]} failed: {result.stderr[:512]}")
            return json.loads(result.stdout)

        def check_staged(self, expected):
            status = self.value("session-host", "status", "--json", program=self.cli)
            self.assertTrue(status["enabled"])
            self.assertEqual(status["host"]["state"], "stopped")
            self.assertEqual(status["image"]["conpty"], "bundled")
            self.assertEqual(Path(status["cli"]["path"]), self.cli)
            self.assertEqual(Path(status["marker"]), self.home / ".config/hgs/local-sessions")
            image = Path(status["image"]["path"])
            self.assertEqual(image.parent, self.home / ".local/share/hgs/host")
            # A local elevated install can work until the next update tries
            # to verify the folder owner. Test this even without --upgrade.
            command = (
                "$ErrorActionPreference='Stop';"
                "$sid=[Security.Principal.WindowsIdentity]::GetCurrent().User;"
                "$owner=(Get-Acl -LiteralPath $env:TEST_HOST_DIR).GetOwner([Security.Principal.SecurityIdentifier]);"
                "if (-not $sid.Equals($owner)) {exit 1}"
            )
            shell = Path(self.env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
            subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", command],
                           env=dict(self.env, TEST_HOST_DIR=str(image.parent)), cwd=self.work,
                           check=True, timeout=30)
            self.assertEqual(status["image"]["sha256"], expected)
            self.assertEqual(status["cli"]["sha256"], expected)
            self.assertEqual(digest(self.cli), expected)
            self.assertEqual(digest(image / "hgs.exe"), expected)
            check_pair(image)
            self.staging_checked = True

        def exercise_resume(self, other, previous):
            # The fake agent implements no provider protocol. The supervisor
            # must deliver the pause and pass the resume argument to a new PID.
            env, record, path = self.kimi_env("saved")
            if previous is None:
                name = f"kimi/{PROJECT}/saved"
                self.hgs("kimi", str(self.project), "--new", "-n", "saved", "-d", env=env)
                ready = self.wait_for("the second local agent", lambda: self.started(path))
                self.assertEqual(ready["argv"], [])
            else:
                name, ready = self.launch_kimi("saved", env, path, previous=previous)
                self.assertEqual(ready["argv"], ["-c"])
            self.assertTrue(os.path.samefile(image_of(ready["pid"]), self.bin / "kimi.exe"))
            self.assertEqual(set(self.sessions()), {other, name})
            self.backend({"op": "request_exit", "pane": self.pane(name)["pane"], "pid": ready["pid"]})
            self.wait_for_exit(ready)
            self.wait_for("the other session to remain alone", lambda: set(self.sessions()) == {other})
            count = 1 if previous is None else 2
            self.assertEqual(len(read_events(record, "start")), count)
            self.assertEqual([x["signal"] for x in read_events(record, "signal")], ["CTRL_BREAK"] * count)
            return ready

        def exercise_session(self, tag, previous=None):
            self.record, self.ready, self.control = (self.root / (tag + suffix)
                                                      for suffix in (".jsonl", ".json", ".control"))
            launch_id = str(uuid.uuid4())
            name, ready = self.launch(tag, launch_id=launch_id)
            self.assertTrue(os.path.samefile(ready["cwd"], self.project))
            self.assertTrue(os.path.samefile(image_of(ready["pid"]), self.bin / "fake_agent.exe"))
            live = self.status()
            self.assertEqual(live["status"]["conpty"], "bundled")
            self.assertEqual(live["host"]["image_hash"], digest(self.cli))
            self.assertEqual(self.sessions()[name]["launch_id"], launch_id)
            pane = self.pane(name)["pane"]
            self.wait_for("bracketed paste", lambda: self.backend(
                {"op": "pane_info", "target": {"pane": pane}, "fields": ["bracketed_paste"]})["text"] == "1")
            text = f"local {tag}\nsecond line"
            self.backend({"op": "paste", "pane": pane, "text": text, "mode": "composer"})
            self.backend({"op": "send", "pane": pane, "keys": [{"named": "Enter"}]})
            self.wait_for("local input", lambda: self.events("enter"))
            self.assertEqual([x["text"] for x in self.events("paste")], [text])
            self.assertEqual(len(self.events("enter")), 1)
            blocked = self.command("session-host", "stop", "--json")
            self.assertNotEqual(blocked.returncode, 0)
            self.assertIn("sessions are running", blocked.stderr)
            # A second CLI connects to the same live host after the launcher exited.
            new_name = name + "-again"
            self.assertEqual(self.command("rename", name, new_name, program=self.cli).returncode, 0)
            paused = self.exercise_resume(new_name, previous)
            self.assertEqual(self.sessions()[new_name]["launch_id"], launch_id)
            self.assertEqual(self.status()["host"]["pid"], live["host"]["pid"])
            self.assertTrue(self.alive(ready))
            self.assertEqual(len(self.events("start")), 1)
            self.control.write_text("exit 0\n", encoding="utf-8")
            self.wait_for_exit(ready)
            self.wait_for("an empty local list", lambda: not self.sessions())
            self.value("session-host", "stop", "--json")
            self.wait_for_hosts()
            self.assertFalse(self.status()["running"])
            self.assertFalse((self.project / ".git").exists())
            lifecycle = "launch and pause" if previous is None else "resume in a new process and pause again"
            print(f"{tag}: two sessions, bundled ConPTY, one paste, reconnect, {lifecycle}, clean stop",
                  flush=True)
            return paused

        def runTest(self):
            original = digest(self.program)
            box = self.value("ls", "--local", "--json")
            self.assertTrue(box["ok"])
            self.assertEqual(box["peers"], [])
            self.assertEqual(box["sessions"], [])
            self.assertFalse(box["local_sessions"])
            self.assertEqual(box["local_host"]["state"], "not-installed")
            self.assertFalse(self.cli.exists())
            first = self.value("session-host", "install", "--json")
            self.assertTrue(first["marker_created"])
            self.check_staged(original)
            self.assertFalse(self.status()["running"])
            print("Fresh profile: control only, then enabled local sessions with no host running", flush=True)

            project = dict(id="project-1", name=PROJECT, color="#123456", folders=[], sessions=[])
            self.value("swarm", "initialize", data={"projects": [project]})
            file = dict(name="notes.txt", mime="text/plain", reference="[File #1]",
                        data_base64=base64.b64encode(DATA).decode())
            content = dict(text="Read [File #1]", attachments=[file])
            request_id = str(uuid.uuid4())
            add = ("task", "add", "--project", PROJECT, "--title", "Local notes",
                   "--request-id", request_id, "--content-json")
            task = self.value(*add, data=content)["task"]["uuid"]
            self.assertEqual(task, request_id)
            plain = self.value("task", "add", "--project", PROJECT, "--content-json",
                               data={"text": "Follow-up without files", "attachments": []})["task"]
            for name in ("fake_agent.exe", "kimi.exe"):
                shutil.copyfile(args.fake_agent, self.bin / name)
            paused = self.exercise_session("first")

            if args.upgrade:
                updated = args.upgrade / "hgs.exe"
                expected = digest(updated)
                self.assertNotEqual(original, expected)
                report = self.value("session-host", "update", "--from", original, "--json", program=updated)
                self.assertFalse(report["marker_created"])
                self.check_staged(expected)
                print("Updated the stopped private host and checked the staged pair and CLI", flush=True)
            self.program = self.cli
            self.assertEqual(self.value(*add, data=content)["task"]["uuid"], task)
            changed = dict(file, data_base64=base64.b64encode(b"X" + DATA[1:]).decode())
            refused = self.command(*add, data=dict(content, attachments=[changed]))
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("creation identity belongs to another input", refused.stderr)
            page = self.value("task", "list", "--project", PROJECT, "--stage", "todo", "--limit", "3")
            self.assertEqual([row["uuid"] for row in page["tasks"]], [task, plain["uuid"]])
            self.assertNotIn("data_base64", json.dumps(page))
            saved = self.value("task", "attachment", task, "--project", PROJECT, "--file", "1")
            self.assertEqual(saved["sha256"], hashlib.sha256(DATA).hexdigest())
            self.assertTrue(base64.b64decode(saved["data_base64"], validate=True) == DATA)
            print(f"Two tasks in order after reopening, {len(DATA)} attachment bytes verified", flush=True)
            self.exercise_session("second", paused)
            report = self.value("session-host", "uninstall", "--json")
            self.assertTrue(report["marker_removed"])
            self.assertFalse(self.value("ls", "--local", "--json")["local_sessions"])

    result = unittest.TextTestRunner(verbosity=2).run(Standalone())
    return int(not result.wasSuccessful() or bool(result.skipped))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--portable", type=Path, required=True, help="Trusted extracted portable folder")
    parser.add_argument("--fake-agent", type=Path, required=True, help="Built fake_agent.exe")
    parser.add_argument("--upgrade", type=Path, help="Trusted folder with a newer same-version hgs.exe")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Run this qualification on Windows.")
    args.portable = args.portable.resolve(strict=True)
    args.fake_agent = args.fake_agent.resolve(strict=True)
    if args.upgrade:
        args.upgrade = args.upgrade.resolve(strict=True)
    check_pair(args.portable)
    return qualify(args)


if __name__ == "__main__":
    sys.exit(main())
