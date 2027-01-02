"""Opt-in WhiteWh correction with real terminals and scripted loopback APIs.

Run the fixture with scripts/extensions/qualify_native_team.sh. Only the test
person at a private tmux pane can make a choice. The extension gets a hint.
"""
from contextlib import chdir
import json
import os
from pathlib import Path
import re
import shlex
import socket
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import test_provider_model_native as native


PACKAGE = "whitewh.teams"
MODE = "Auto mode can't check actions in this session"
REVIEW = "Do you want to proceed?"


@unittest.skipUnless(sys.platform == "linux" and os.environ.get("ZERUS_TEST_WHITEWH_NATIVE") == "1"
                     and os.environ.get("ZERUS_TEST_DISPOSABLE_HOOKS") == "1",
                     "requires the disposable dual-client fixture")
class NativeTeam(native.DirectModelFixture, unittest.TestCase):
    def setUp(self):
        self.assertEqual([name for _, name in socket.if_nameindex()], ["lo"])
        super().setUp()
        self.profile()
        fx = self.fx
        (fx.bin / "claude").unlink()
        (fx.bin / "claude").symlink_to(Path(os.environ["HGS_CLAUDE_TEST_BIN"]).resolve(strict=True))
        home = fx.root / ".claude"
        home.mkdir(mode=0o700)
        profile = dict(hasCompletedOnboarding=True, hasSeenAutoDefaultNudge=True, theme="dark", autoUpdates=False,
                       projects={str(fx.project): dict(hasTrustDialogAccepted=True, hasCompletedProjectOnboarding=True)})
        for path in (fx.root / ".claude.json", home / ".claude.json"):
            path.write_text(json.dumps(profile))
        fx.env.update(CLAUDE_CONFIG_DIR=str(home), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
                      DISABLE_AUTOUPDATER="1", CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL="1",
                      DISABLE_TELEMETRY="1", DISABLE_ERROR_REPORTING="1", LANG="C.UTF-8")
        fx.hgs("account", "permissions", "native-claude", "--mode", "provider", cwd=fx.project)
        fx.hgs("graph", "snapshot", "--json", cwd=fx.project)
        config = fx.root / "cfg/model-servers.json"
        config.touch(mode=0o600)
        config.write_text(json.dumps(dict(version=1, servers=[
            dict(name=agent, kind=kind, base_url=self.url + "/v1")
            for agent, kind in (("codex", "openai"), ("claude", "anthropic"))])))
        self.enterContext(patch.object(tempfile, "tempdir", fx.env["TMPDIR"]))
        self.enterContext(chdir(fx.project))
        self.enterContext(patch.dict(os.environ, fx.env, clear=True))
        self.enterContext(patch.object(sys, "path", [str(native.test_pause.REPO), *sys.path]))
        from scripts.extensions.provider_lab import session_desktop, session_host

        self.desktop = session_desktop
        self.cli = str(native.test_pause.HGS)
        self.registry = fx.root / "providers"
        self.calls = []
        self.commands = {}
        self.reviewed = set()
        self.hooks = self.stayed = self.notice = False
        self.enterContext(patch.object(native.model_api_fixture, "plan", self.plan))

        def run(host, argv, stdin):
            self.assertEqual(argv[0], self.cli)
            return fx.custody.run(argv, env=fx.env, cwd=fx.project, input=stdin or b"", capture_output=True,
                                  timeout=host.cli_timeout, check=True).stdout

        self.enterContext(patch.object(session_host.Host, "_run", run))

    def plan(self, body, project):
        api = native.model_api_fixture
        prompt = api.typed(body) or ""
        stage = re.match(r"(Work|Review) #1 A([12])\. ", prompt)
        if not stage or not prompt.endswith("Do not send a chat result."):
            return "text", api.REPLY
        if api.results(body):
            return "text", api.DONE
        ticket, = re.findall(r"^Zerus result ticket ([a-f0-9-]{36})$", prompt, re.M)
        if str(uuid.UUID(ticket)) != ticket or ticket in self.commands:
            self.calls.append("unexpected ticket")
            return "text", api.REPLY
        # The API exercises the real result path. No instruction or other
        # model-provided string is interpreted as a command.
        job = stage.groups()
        self.calls.append((job, body.get("model")))
        if job[0] == "Work":
            number = 41 if job[1] == "1" else 42
            reply = json.dumps(dict(ticket=ticket, value=1))
            command = (f"echo {number} > answer.txt && "
                       "/fixture/hgs extension provider result --json <<< " + shlex.quote(reply))
        else:
            command = "python3 -IB check.py " + ticket
            if self.folded:
                command = "printf '%s' '" + "example " * 170 + "' > /dev/null && " + command
        self.commands[ticket] = (job, command)
        if job[0] == "Work" and "exec_command" in api.tool_names(body):
            return "tool", "exec_command", dict(cmd=command, login=False)
        if job[0] == "Review" and "Bash" in api.tool_names(body):
            return "tool", "Bash", dict(command=command)
        return "text", api.REPLY

    def dispatch(self, op, **args):
        return self.desktop.dispatch(self.registry, dict(op=op, **args), cli=self.cli)

    def display(self, op, **args):
        return self.dispatch("display", request=dict(provider=PACKAGE, op=op, **args))

    def click(self, action, **args):
        page = dict(surface="page", selection=None)
        offer = self.display("view", **page)
        result = self.display("command", **page, id=action, token=offer["token"], **args)
        self.assertEqual(result["status"], "applied")

    def attention(self, name):
        info = self.inspect(name)
        self.assertEqual((info["activity"], info["phase"]), ("busy", "approval"))
        card, = info["pending_questions"]
        self.assertEqual(card["source"], "claude_terminal_choice")
        self.assertFalse(card["can_answer"])
        self.assertFalse(card["answer_transport"])
        self.assertFalse(card["questions"][0]["options"])
        self.assertFalse(card["questions"][0]["body"])
        self.assertTrue(all(token not in str(card) for token in self.commands.copy()))
        self.assertNotIn(self.url.split("//")[1], str(card))
        summary = json.loads(self.fx.hgs("inspect", name, "--summary", "--work-count", cwd=self.fx.project))
        self.assertEqual(summary["phase"], "approval")
        self.assertEqual(info["attention_started"], card["created_at"])
        return info["attention_id"], info["attention_started"]

    def running(self, name):
        info = self.inspect(name)
        if info["phase"] != "tool" or info["pending_questions"]:
            return False
        self.assertEqual(info["activity"], "busy")
        self.assertEqual(info["activity_summary"], "Bash")
        self.assertNotIn("attention_id", info)
        listing = json.loads(self.fx.hgs("ls", "--local", "--json", cwd=self.fx.project))
        row, = [r for r in listing["sessions"] if r["name"] == name]
        self.assertEqual((row["phase"], row["activity"]), ("tool", "busy"))
        self.assertEqual(row["activity_summary"], "Bash")
        summary = json.loads(self.fx.hgs("inspect", name, "--summary", "--work-count", cwd=self.fx.project))
        self.assertEqual(summary["phase"], "tool")
        return True

    def person(self, start):
        name = start["name"]
        binding = self.fx.binding(name)
        self.assertEqual(start["request"], binding["launch_id"])
        self.assertEqual(binding["model_server"]["root"], self.url)
        if start["id"] == "start-2":
            if not self.hooks:
                info = self.inspect(name)
                if any(q["source"] == "codex_hooks_trust" for q in info["pending_questions"]):
                    self.accept_fixture_hooks(info, binding)
                    self.hooks = True
            return
        self.assertEqual(start["id"], "start-4")
        self.assertEqual(binding["model_server"]["server"], "claude")
        pane = binding["pane"]

        def capture():
            return self.fx.t("capture-pane", "-p", "-t", pane)

        screen = capture()
        if not self.stayed:
            if MODE in screen and "enter to stay in auto mode" in screen and self.url.split("//")[1] in screen:
                identity = self.attention(name)
                if self.prompt is None:
                    self.prompt = identity
                    self.first_seen = time.monotonic()
                self.assertEqual(identity, self.prompt)
                # Wait until a scheduler tick observes the actual decision.
                notices = self.display("groups", notices="1").get("notices", [])
                if time.monotonic() - self.first_seen >= 6 and any("Needs attention" in label for label in notices):
                    self.assertFalse(any(t in str(notices) for t in self.commands.copy()))
                    self.notice = True
                    self.assertTrue("enter to stay in auto mode" in capture())
                    self.fx.t("send-keys", "-t", pane, "Enter")
                    self.stayed = True
            return
        if MODE not in screen or REVIEW not in screen or "❯ No" not in screen:
            return

        if self.folded:
            self.assertRegex(screen, r"↑ \d+ more lines")
            self.attention(name)
            self.observed_fold = True
            return

        # The test person approves only this private pane's exact, single
        # result. A new menu, another command or the default No ends the test.
        def matches(text):
            parts = re.split(r"(?m)^[ \t]*╌{20,}[ \t]*$", text.rsplit("─", 1)[-1])
            if len(parts) != 3 or not parts[0].strip().startswith("Bash command\n"):
                return []
            rows = [line.strip() for line in parts[1].strip().splitlines()]
            if len(rows) == 1:
                shown = rows[0].removeprefix("│ ")
            elif rows and all(row.startswith("│ ") for row in rows):
                shown = "".join(row[2:] for row in rows)
            else:
                return []
            return [ticket for ticket, (job, command) in self.commands.copy().items()
                    if job[0] == "Review" and shown == command]

        ticket, = matches(screen)
        if ticket in self.reviewed:  # Previous frame while the terminal redraws.
            return
        self.attention(name)
        self.assertEqual((self.fx.project / "check.py").read_text(), self.check_script)
        self.fx.t("send-keys", "-t", pane, "Down")
        self.wait("Expected one-time Yes", lambda: "❯ Yes" in capture())
        # Re-read the same selected row after Claude's menu redraw.
        time.sleep(.5)
        after = capture()
        self.assertTrue(matches(after) == [ticket] and REVIEW in after and "❯ Yes" in after)
        self.fx.t("send-keys", "-t", pane, "Enter")
        self.reviewed.add(ticket)
        if len(self.reviewed) == 1:
            self.wait("The approved check stayed at Needs attention", lambda: self.running(name))

    def test_worker_corrects_a_returned_task_after_the_reviewers_native_wait(self):
        self.exercise(folded=False)

    def test_tall_command_is_visible_but_the_fixture_never_approves_it(self):
        self.exercise(folded=True)

    def exercise(self, *, folded):
        self.folded = folded
        self.prompt = None
        self.observed_fold = False
        self.resumed = False
        # The first check deliberately outlasts one status poll after Yes.
        # Its verdict depends on the worker's file, not the attempt number.
        self.check_script = """
import json, pathlib, subprocess, sys, time
passed = pathlib.Path("answer.txt").read_text() == "42\\n"
if not passed:
    time.sleep(17)
subprocess.run(["/fixture/hgs", "extension", "provider", "result", "--json"], check=True,
               input=json.dumps(dict(ticket=sys.argv[1], value=1 if passed else 4)), text=True)
"""
        (self.fx.project / "check.py").write_text(self.check_script)
        source = native.test_pause.REPO / "examples/whitewh/whitewh.py"
        ready, = self.dispatch("add", source=source.read_text())["providers"]
        info = self.fx.project.stat()
        targets = [dict(agent=a, computer="", folder=str(self.fx.project), device=str(info.st_dev),
                        inode=str(info.st_ino), server=dict(name=a, root=self.url), model=native.MODEL)
                   for a in ("codex", "codex", "codex", "claude")]
        enabled, = self.dispatch("enable", id=PACKAGE, generation=ready["generation"], digest=ready["digest"],
                                 scope=dict(targets=targets))["providers"]
        pin = dict(id=PACKAGE, generation=enabled["generation"])
        try:
            self.click("add", value="Write the product of six and seven in answer.txt")
            self.assertTrue(self.dispatch("tick", **pin)["idle"])
            self.click("approve")
            deadline = time.monotonic() + 85
            while True:
                state = self.dispatch("tick", **pin)
                with self.desktop.local_tool(self.registry, PACKAGE, ready["digest"],
                                             generation=pin["generation"]) as host:
                    rows = host.audit()
                if state["idle"]:
                    break
                self.assertLess(time.monotonic(), deadline, [row["id"] for row in rows])
                for row in rows:
                    if row["op"] == "start" and row.get("name"):
                        self.person(row)
                if self.observed_fold:
                    self.assertFalse(self.reviewed)
                    self.assertEqual((rows[-1]["id"], rows[-1]["result"]), ("review-1-1", None))
                    return
                if len(self.reviewed) == 1 and rows[-1]["id"] == "review-1-1" and rows[-1]["result"] is None:
                    if not self.display("groups", notices="1")["notices"]:
                        self.resumed = True
                time.sleep(.2)
            self.assertFalse(folded)
            self.assertTrue(self.resumed)
            self.assertEqual((self.fx.project / "answer.txt").read_text(), "42\n")
            self.assertTrue(self.hooks and self.notice and self.stayed)
            self.assertEqual(len(self.reviewed), 2)
            self.assertEqual([(r["id"], r["result"]) for r in rows], [
                ("start-2", None), ("work-1-1", 1), ("start-4", None), ("review-1-1", 4),
                ("work-1-2", 1), ("review-1-2", 1)])
            self.assertTrue(all(r["state"] == "confirmed" for r in rows))
            self.assertEqual(self.calls, [((stage, attempt), native.MODEL)
                                         for attempt in ("1", "2") for stage in ("Work", "Review")])
            self.assertFalse(self.display("groups", notices="1")["notices"])
        finally:
            self.dispatch("disable", **pin)


if __name__ == "__main__":
    unittest.main()
