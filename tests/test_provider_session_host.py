"""Private tmux, genuine guarded hgs sends and native provider results.

HGS_TEST_BIN=/absolute/path/to/hgs ZERUS_TEST_BWRAP=1 python3 -B tests/test_provider_session_host.py
"""
from contextlib import closing
from hashlib import sha256
import json
import os
import sys
import time
import unittest
from unittest.mock import patch

import test_pause
import test_provider_result_native as native


# Like test_input, draw an empty prompt and consume only bracketed paste plus
# Enter. Claude shows the collapsed paste and records Enter in its transcript.
TERMINAL = r'''
from datetime import datetime, timezone
import tty

def prompt(text=""):
    marker = "❯ " if agent == "claude" else "› "
    shown = marker + text
    if agent == "claude" and text:
        rule = "─" * os.get_terminal_size(0).columns
        shown = f"{rule}\r\n{shown}\r\n{rule}\r\n  paste again to expand\x1b[2;{len(shown)+1}H"
    os.write(1, ("\x1b[?2004h\x1b[2J\x1b[H" + shown).encode())

tty.setraw(0)
prompt(os.environ.get("ZERUS_FIXTURE_DRAFT", ""))
pending = b""
sys.stdin = iter(lambda: os.read(0, 4096), b"")
'''

ANSWER = '    value = {"Add 19 and 23": 42, "Classify plum as fruit (1) or vegetable (2)": 1}[item]'

PROBE = r'''
    pending += line
    start, end = b"\x1b[200~", b"\x1b[201~"
    if end not in pending:
        continue
    assert pending.startswith(start)
    work, _, tail = pending[len(start):].partition(end)
    text = work.decode()
    if not tail:
        if agent == "claude":
            prompt("[Pasted text #1 +%d lines]" % text.count("\n"))
        continue
    assert tail == b"\r"
    pending = b""
    if agent == "claude":
        stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        with (home / "history" / (sid + ".jsonl")).open("a") as transcript:
            transcript.write(json.dumps(dict(type="user", promptSource="typed", timestamp=stamp,
                                              message=dict(role="user", content=text))) + "\n")
    prompt()

    item = text.splitlines()[0]
    ticket, = [v.removeprefix("Zerus result ticket ") for v in text.splitlines()
               if v.startswith("Zerus result ticket ")]
__ANSWER__
    # A fixture produces answers immediately, even while the sender is
    # publishing session evidence. Retry only the idempotent result on
    # transient caller refusal. No launch or input is ever retried.
    import time
    body = json.dumps(dict(ticket=ticket, value=value))
    for delay in (0, .1, .3):
        time.sleep(delay)
        submission = subprocess.run([__CLI__, "extension", "provider", "result", "--json"],
                                    input=body, text=True, capture_output=True, timeout=10)
        if not submission.returncode or (submission.stdout or submission.stderr).strip() != '{"error":"result"}':
            break
    with (home / ("answers-" + agent)).open("a") as log:
        log.write(json.dumps([submission.returncode, submission.stdout, submission.stderr]) + "\n")
    continue
'''.replace("__ANSWER__", ANSWER)


# The packages share local request IDs. Both persist the complete operation
# before using the port and consult only its receipt on subsequent calls.
PORT = '''
import json
from pathlib import Path

def dispatch(path, call, request):
    assert Path.cwd() == Path("/state")
    reply = call({"op": "receipt", "request": request})
    marker = path.with_suffix("." + request["id"])
    if reply["status"] == "absent" and not marker.exists():
        marker.touch()
        return call(request)
    return reply
'''

TALLY = PORT + '''
def native_step(path, call):
    if not path.exists():
        target, = call({"op": "targets"})["targets"]
        path.write_text(json.dumps(dict(op="start", id="a", target=target)))
    request = json.loads(path.read_text())
    reply = dispatch(path, call, request)
    if "session" in reply:
        path.write_text(json.dumps(dict(op="send", id="b", session=reply["session"], text="Add 19 and 23")))
    if "result" in reply:
        return {"sum": reply["result"]}
    return {"phase": request["op"], "status": reply["status"]}
'''

CATALOG = PORT + '''
def native_step(path, call):
    if path.exists():
        fruit, job = json.loads(path.read_text())
    else:
        fruit = "plum"
        job = dict(op="start", id="a", target=call({"op": "targets"})["targets"][0])
        path.write_text(json.dumps([fruit, job]))
    reply = dispatch(path, call, job)
    if "session" in reply:
        classify = dict(op="send", id="b", session=reply["session"],
                        text=f"Classify {fruit} as fruit (1) or vegetable (2)")
        path.write_text(json.dumps([fruit, classify]))
    if "result" in reply:
        return {fruit: {1: "fruit", 2: "vegetable"}[reply["result"]]}
    return {"phase": job["op"], "status": reply["status"]}
'''


@unittest.skipUnless(test_pause.TMUX and sys.platform == "linux" and os.environ.get("ZERUS_TEST_BWRAP") == "1",
                     "requires Linux, tmux and ZERUS_TEST_BWRAP=1")
class SessionHost(unittest.TestCase):
    def setUp(self):
        fixture = self.fixture = native.ProviderResults()
        loop = "for line in sys.stdin:\n"
        with patch.object(test_pause, "AGENT", test_pause.AGENT.replace(loop, TERMINAL + loop, 1)), \
                patch.object(native, "PROBE", PROBE):
            fixture.setUp()
        self.addCleanup(fixture.tearDown)
        self.machine = json.loads(fixture.hgs("graph", "snapshot", "--json"))["machine_id"]
        self.project = native.uid()
        with patch.object(sys, "path", [str(test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab.session_host import Host

        self.Host = Host
        self.sends = []
        self.lookups = {}
        self.calls = []

        def run(host, argv, stdin):
            self.assertEqual(str(argv[0]), str(test_pause.HGS))
            if "send" in argv:
                self.assertEqual(argv[1:4], ["--expect-machine", self.machine, "send"])
                self.assertEqual(argv[5:], ["--delivery-outcome-v2", "--json"])
                data = json.loads(stdin)
                binding = fixture.binding(argv[4])
                self.assertEqual(data["expected_run_id"], binding["run_id"])
                self.assertEqual(data["expected_conversation_id"], binding["conversation_id"])
                self.assertIs(data["only_when_idle"], True)
                self.assertFalse(self.lookups[data["request_id"]]["key"] in data["text"])
                self.sends.append((argv[4], data["request_id"], sha256(stdin).hexdigest()))
            if "expect" in argv:
                lookup = json.loads(stdin)
                del lookup["origin"]
                self.lookups[lookup["request"]] = lookup
            return fixture.custody.run(argv, env=fixture.env, cwd=fixture.project, input=stdin or b"",
                                       capture_output=True, timeout=20, check=True).stdout

        connect = Host.connect

        def watch(host, generation):
            port = connect(host, generation)

            def dispatch(request):
                self.calls.append(request)
                return port(request)

            return dispatch

        self.enterContext(patch.dict(os.environ, fixture.env, clear=True))
        self.enterContext(patch.object(Host, "_run", run))
        self.enterContext(patch.object(Host, "connect", watch))

    def install(self, name, agent, source):
        root = self.fixture.root / name
        program = root.with_suffix(".py")
        program.write_text(source)
        slot = dict(agent=agent, account="native-" + agent, folder=str(self.fixture.project))
        review = dict(package="test." + name, project=self.project, sha256=sha256(program.read_bytes()).hexdigest(),
                      expires=int(time.time()) + 600, limit=20,
                      targets=[dict(machine=self.machine, slots=[slot])])
        return self.Host.install(root, program, review, cli=test_pause.HGS)

    def pump_until(self, host, predicate):
        def poll():
            host.pump()
            return predicate()

        self.fixture.wait(poll)

    def enqueue_send(self, host):
        self.assertEqual(host.step(), dict(phase="start", status="unknown"))
        self.pump_until(host, lambda: host.step() == dict(phase="start", status="confirmed"))
        self.assertEqual(host.step(), dict(phase="send", status="unknown"))
        send = self.calls[-1]
        self.assertEqual((send["op"], send["id"]), ("send", "b"))
        return send

    def check_recovery(self, host, request, result):
        self.calls.clear()
        self.pump_until(host, lambda: host.step() == result)
        self.assertEqual(host.step(), result)
        self.assertTrue(self.calls)
        self.assertEqual(self.calls, [dict(op="receipt", request=request)] * len(self.calls))
        port = host.connect(host.generation)
        self.assertEqual(port(dict(op="receipt", request=dict(request, text="changed"))),
                         dict(status="refused", reason="conflict"))
        audit = host.audit()
        self.assertEqual([r["state"] for r in audit], ["confirmed", "confirmed"])
        self.assertEqual(audit[1]["delivery"], "submitted")
        lookup = self.lookups[audit[1]["request"]]
        self.assertEqual(lookup["input_sha256"], audit[1]["digest"])
        self.assertFalse(any(value in json.dumps(audit) for value in (request["text"], lookup["key"])))
        host.remove()
        self.assertIs(self.fixture.cli("receipt", lookup)["active"], False)

    def check_mismatched_delivery(self, host):
        name, message, digest = self.sends[1]
        original = host._run

        def mismatch(argv, stdin):
            self.assertEqual(argv[1:], ["--expect-machine", self.machine, "delivery", "receipt", name, "--json"])
            query = json.loads(stdin)
            self.assertEqual(query["schema"], 2)
            self.assertEqual(query["message_request_id"], message)
            self.assertEqual(query["native_digest"], digest)
            reply = json.loads(original(argv, stdin))
            self.assertEqual((reply["status"], reply["proof"], reply["schema"]),
                             ("submitted", "original_receipt", 2))
            return json.dumps(dict(reply, native_digest="0" * 64)).encode()

        with patch.object(host, "_run", mismatch):
            host.pump()
        self.assertEqual(host.audit()[-1]["state"], "unknown")

    def lose_send_reply(self, host):
        # Let the real CLI complete, then discard its reply to the operator.
        original = host._run

        def lose_reply(argv, stdin):
            out = original(argv, stdin)
            if "send" in argv:
                self.assertEqual(json.loads(out)["status"], "submitted")
                raise TimeoutError("lost reply")
            return out

        with patch.object(host, "_run", lose_reply):
            host.pump()
        self.assertEqual(host.audit()[-1]["state"], "unknown")
        self.assertEqual(host.audit()[-1]["problem"], "unavailable")

    def wait_for_result(self, agent):
        log = self.fixture.root / ("answers-" + agent)
        self.fixture.wait(lambda: log.exists() and log.read_text().endswith("\n"))
        (rc, out, err), = map(json.loads, log.read_text().splitlines())
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out), {"status": "confirmed"})

    def test_isolated_programs_recover_their_own_result_after_restart(self):
        with closing(self.install("tally", "codex", TALLY)) as tally, \
                closing(self.install("catalog", "claude", CATALOG)) as catalog:
            add = self.enqueue_send(tally)
            label = self.enqueue_send(catalog)
            self.assertNotEqual(add["session"], label["session"])
            self.assertEqual(tally.connect(catalog.generation)(dict(op="targets")),
                             dict(status="refused", reason="inactive"))
            self.assertEqual(tally.connect(tally.generation)(dict(label, id="c")),
                             dict(status="refused", reason="session"))
            self.assertFalse(self.sends)
            self.pump_until(tally, lambda: bool(self.sends))
            self.lose_send_reply(catalog)

        # Neither the provider nor its operator is needed to accept the result.
        for agent in ("codex", "claude"):
            self.wait_for_result(agent)
        # A recorded result and delivery receipt outlive the original worker.
        self.fixture.hgs("pause", self.sends[1][0])
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as tally:
            self.check_recovery(tally, add, {"sum": 42})
        with closing(self.Host(self.fixture.root / "catalog", cli=test_pause.HGS)) as catalog:
            self.check_mismatched_delivery(catalog)
            self.check_recovery(catalog, label, {"plum": "fruit"})
        self.assertEqual(len(self.sends), 2)
        self.assertNotEqual(self.sends[0][1], self.sends[1][1])

    def test_wrong_immediate_digest_requires_the_original_receipt(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            request = self.enqueue_send(host)
            original = host._run

            def mismatch(argv, stdin):
                out = original(argv, stdin)
                if "send" in argv:
                    reply = json.loads(out)
                    self.assertEqual(reply["digest"], sha256(stdin).hexdigest())
                    self.assertEqual(reply["transport"], "terminal")
                    return json.dumps(dict(reply, digest="0" * 64)).encode()
                return out

            with patch.object(host, "_run", mismatch):
                self.pump_until(host, lambda: bool(self.sends))
            self.assertEqual(host.audit()[-1]["state"], "unknown")
            self.assertIsNone(host.audit()[-1]["delivery"])
            self.check_recovery(host, request, {"sum": 42})
            self.assertEqual(len(self.sends), 1)

    def test_missing_delivery_receipt_leaves_delivery_unknown_despite_confirmed_result(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.enqueue_send(host)
            self.lose_send_reply(host)
            self.wait_for_result("codex")
            _, request_id, _ = self.sends[0]
            receipt = self.fixture.root / "state/input_receipts" / (request_id + ".json")
            receipt.rename(self.fixture.root / "held")
            host.pump()
            self.assertEqual(host.step(), {"sum": 42})
            self.assertEqual(host.audit()[-1]["delivery"], "unknown")
            self.assertEqual(len(self.sends), 1)

    def test_interrupted_start_recovers_only_the_original_launch(self):
        class Interrupted(BaseException):
            pass

        with closing(self.install("tally", "codex", TALLY)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            original = host._run

            def interrupt(argv, stdin):
                out = original(argv, stdin)
                if "--launch-id" in argv:
                    raise Interrupted
                return out

            with patch.object(host, "_run", interrupt), self.assertRaises(Interrupted):
                host.pump()

        name, = self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines()
        self.fixture.wait(lambda: self.fixture.binding(name).get("conversation_id"))
        other = self.fixture.launch("codex", "other")
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            host.pump()
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            with self.assertRaisesRegex(ValueError, "wrong launch"):
                host.recover_start("a", other)
            host.recover_start("a", name)
            self.assertEqual(host.step(), dict(phase="start", status="confirmed"))
            entry, = host.audit()
            self.assertEqual(entry["name"], name)
            self.assertEqual(entry["request"], self.fixture.binding(name)["launch_id"])
        self.assertCountEqual(self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines(), [name, other])

    def test_only_a_native_refusal_can_retire_a_blocked_send(self):
        self.fixture.env["ZERUS_FIXTURE_DRAFT"] = "existing draft"
        with closing(self.install("catalog", "claude", CATALOG)) as host:
            self.enqueue_send(host)
            host.pump()
            self.assertEqual(host.audit()[-1]["state"], "unknown")
            host.pump()
            entry = host.audit()[-1]
            self.assertEqual((entry["state"], entry["delivery"]), ("refused", "not_offered"))
            receipt = self.fixture.cli("receipt", self.lookups[entry["request"]])
            self.assertEqual(receipt["status"], "abandoned")
            self.assertEqual(len(self.sends), 1)
            self.assertFalse((self.fixture.root / "answers-claude").exists())

    def test_a_replacement_run_cannot_receive_queued_work(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            send = self.enqueue_send(host)
            name, = self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines()
            old = self.fixture.binding(name)
            self.fixture.hgs("pause", name)
            self.fixture.resume(name)
            resumed = self.fixture.binding(name)
            self.assertEqual(resumed["session_id"], old["session_id"])
            self.assertEqual(resumed["conversation_id"], old["conversation_id"])
            self.assertNotEqual(resumed["run_id"], old["run_id"])
            host.pump()
            self.assertEqual(host.connect(host.generation)(dict(op="receipt", request=send)),
                             dict(status="refused", reason="stale"))
            self.assertFalse(self.sends)

    def test_revoke_fences_pending_work_and_removal_preserves_its_history(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            request = self.enqueue_send(host)
            saved_port = host.connect(host.generation)
            self.assertEqual(saved_port(dict(op="receipt", request=request)), {"status": "unknown"})
            host.revoke()
            self.assertEqual(saved_port(request), dict(status="refused", reason="inactive"))
            with self.assertRaises(ValueError):
                host.pump()
            host.remove()
            audit = host.audit()
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as removed:
            self.assertEqual(removed.audit(), audit)
            self.assertEqual(removed.connect(removed.generation)(request),
                             dict(status="refused", reason="inactive"))
            with self.assertRaises(ValueError):
                removed.step()
        self.assertFalse(self.sends)


if __name__ == "__main__":
    unittest.main()
