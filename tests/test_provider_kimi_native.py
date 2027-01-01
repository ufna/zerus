"""Session provider proofs using the sealed Kimi Code release.

The standard Linux and macOS inventory uses the public operator port directly.
Use the HGS_KIMI_TEST_* inputs of test_kimi_native and set ZERUS_TEST_BWRAP=1
on Linux to additionally run the Tally program inside Bubblewrap.
Only the fixture's private image, platform, local model and tmux are used.
"""
from contextlib import closing
import hashlib
import io
import json
import os
import re
import shlex
import sys
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid


def tally_ticket(messages):
    """Only the current task can request a result. Kimi can append its own reminders."""
    for message in reversed(messages):
        if message.get("role") != "user":
            return None
        text = message.get("content")
        if isinstance(text, list):
            text = "".join(part.get("text", "") for part in text if isinstance(part, dict)
                           and not re.fullmatch(r'<hook_result hook_event="[^"]+">\n.*</hook_result>',
                                                part.get("text", ""), re.S))
        if not isinstance(text, str):
            return None
        if text.startswith("<system-reminder>\n") and text.rstrip().endswith("</system-reminder>"):
            continue
        prefix = "Add 19 and 23\n\nZerus result ticket "
        if not text.startswith(prefix) or text.count("Zerus result ticket ") != 1:
            return None
        value = text[len(prefix):].partition("\n")[0]
        try:
            ticket = uuid.UUID(value)
        except ValueError:
            return None
        return value if ticket.int and str(ticket) == value else None


class TicketFixture(unittest.TestCase):
    def check_ticket(self, source, exercise):
        import test_kimi_native as native
        import test_kimi_approvals_native as tools
        import test_pause
        with patch.object(sys, "path", [str(test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab.session_host import Host

        class TicketModel(tools.Model):
            """Use the native Bash tool only for the fixture's exact task and ticket."""
            def do_POST(self):
                if self.path.startswith(tools.PLATFORM + "/"):
                    return super().do_POST()
                raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                body = json.loads(raw or b"{}")
                # The threaded model shares only its request log. A parallel or
                # subsequent completion must never inherit this command.
                model = SimpleNamespace(requests=self.server.requests, plan=False, tool=None, arguments=None)
                ticket = tally_ticket(body.get("messages", []))
                if ticket:
                    answer = json.dumps(dict(ticket=ticket, value=42))
                    model.command = ("printf '%s' " + shlex.quote(answer) + " | "
                                     + shlex.quote(str(test_pause.HGS)) + " extension provider result --json")
                    model.tool = "Bash"
                with patch.object(self, "server", model), patch.object(self, "rfile", io.BytesIO(raw)):
                    super().do_POST()

        fx = native.NativeKimi()
        fx.id = self.id  # Attribute native image checks and fixture custody to this case.
        self.addCleanup(fx.doCleanups)
        fx.setUp()
        self.addCleanup(fx.tearDown)
        self.enterContext(patch.dict(os.environ, fx.env, clear=True))
        machine = json.loads(fx.hgs("graph", "snapshot", "--json"))["machine_id"]
        launch = str(uuid.uuid4())
        hgs = fx.hgs

        def launch_with_identity(*args, **kwargs):
            if args[:1] == ("kimi",):
                args = (*args, "--new", "--launch-id", launch)
            return hgs(*args, **kwargs)

        # A person's independent, established conversation precedes installation.
        with patch.object(fx, "hgs", launch_with_identity):
            name = fx.launch()
        fx.hgs("extension", "provider", "origin", name, "--json", rc=1)
        receipt = fx.send(name, fx.payload(name, "Existing private conversation"))
        fx.until(lambda: fx.settled(name, receipt), name)
        origin = json.loads(fx.hgs("extension", "provider", "origin", name, "--json"))
        self.assertEqual(origin["launch_id"], launch)
        self.assertEqual(origin["conversation_id"], fx.binding(name)["conversation_id"])
        self.assertRegex(origin["conversation_id"], r"^session_[0-9a-f-]{36}$")

        fx.model_server.RequestHandlerClass = TicketModel
        program = fx.root / "tally.py"
        program.write_text(source)
        slot = dict(agent="kimi", account="native-kimi", folder=str(fx.project), existing=origin)
        review = dict(package="test.tally", project=str(uuid.uuid4()), sha256=hashlib.sha256(program.read_bytes()).hexdigest(),
                      expires=int(time.time()) + 600, limit=2, targets=[dict(machine=machine, slots=[slot])])
        with closing(Host.install(fx.root / "operator", program, review, cli=test_pause.HGS)) as host:
            def settle(**expected):
                request = host.audit()[-1]["request"]

                def poll():
                    host.pump()
                    row = host.audit()[-1]
                    self.assertEqual(row["request"], request)
                    self.assertNotEqual(row["state"], "refused", row["problem"])
                    return all(row[key] == value for key, value in expected.items())

                fx.until(poll, name, seconds=30)

            prompt = exercise(host, settle)
            if prompt is not None:
                self.assertEqual(fx.held(prompt), 1)
            self.assertEqual([row["op"] for row in host.audit()], ["start", "send"])
            self.assertEqual(json.loads(fx.hgs("extension", "provider", "origin", name, "--json")), origin)
            host.revoke()


@unittest.skipUnless(sys.platform in ("linux", "darwin") and os.environ.get("HGS_KIMI_TEST_BIN"),
                     "requires isolated native Kimi on Linux or macOS")
class KimiOperator(TicketFixture):
    def test_existing_kimi_submits_its_original_operator_ticket(self):
        def direct(host, settle):
            dispatch = host.connect(host.generation)
            target, = dispatch(dict(op="targets"))["targets"]
            start = dict(op="start", id="a", target=target)
            self.assertEqual(dispatch(start), dict(status="unknown"))
            settle(op="start", state="confirmed")
            attached = dispatch(dict(op="receipt", request=start))
            self.assertEqual(attached["status"], "confirmed")
            send = dict(op="send", id="b", session=attached["session"], text="Add 19 and 23")
            self.assertEqual(dispatch(send), dict(status="unknown"))
            settle(op="send", state="confirmed", delivery="submitted", result=42)
            self.assertEqual(dispatch(dict(op="receipt", request=send)), dict(status="confirmed", result=42))

        # The installation needs an approved digest. No guest program runs here.
        self.check_ticket("# Native operator contract\n", direct)


@unittest.skipUnless(sys.platform == "linux" and os.environ.get("HGS_KIMI_TEST_BIN")
                     and os.environ.get("ZERUS_TEST_BWRAP") == "1", "requires isolated native Kimi on Linux")
class KimiProvider(TicketFixture):
    def test_selected_original_kimi_process_submits_its_own_ticket(self):
        import test_provider_session_host as packages

        def guest(host, settle):
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            settle(op="start", state="confirmed")
            self.assertEqual(host.step(), dict(phase="start", status="confirmed"))
            self.assertEqual(host.step(), dict(phase="send", status="unknown"))
            settle(op="send", state="confirmed", delivery="submitted", result=42)
            wire, = host.db.execute("SELECT wire FROM effects WHERE op='send'").fetchone()
            prompt = json.loads(wire)["text"]
            self.assertEqual(host.step(), {"sum": 42})
            return prompt

        self.check_ticket(packages.TALLY, guest)


if __name__ == "__main__":
    unittest.main()
