"""Private tmux, native owner admission, guarded sends and provider results.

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
        self.admissions = {}

        def run(host, argv, stdin):
            self.assertEqual(str(argv[0]), str(test_pause.HGS))
            # The operator must never fall back to raw launch or delivery,
            # even if it runs on the same machine as the owner.
            self.assertNotIn("--launch-id", argv)
            if "authorize" in argv:
                scope = json.loads(stdin)
                self.assertEqual(scope["owner"], self.machine)
                self.assertEqual(scope["generation"], host.generation)
                self.assertEqual(scope["slots"], [
                    dict(slot, target=target, slot=i)
                    for target, approved in host.targets.items()
                    for i, slot in enumerate(approved["slots"])
                ])
            if "start" in argv or "send" in argv:
                op = "start" if "start" in argv else "send"
                self.assertEqual(argv[1:], ["extension", "provider", op, "--json"])
                action = json.loads(stdin)
                request = action["request"]
                self.assertNotIn(request, self.admissions)
                self.admissions[request] = (host.generation, op, action["input_sha256"])
            if "send" in argv:
                data = json.loads(action["wire"])
                name = action["origin"]["name"]
                binding = fixture.binding(name)
                self.assertEqual(data["request_id"], request)
                self.assertEqual(action["input_sha256"], self.lookups[request]["input_sha256"])
                self.assertEqual(data["expected_run_id"], binding["run_id"])
                self.assertEqual(data["expected_conversation_id"], binding["conversation_id"])
                self.assertIs(data["only_when_idle"], True)
                self.assertNotIn(self.lookups[request]["key"], data["text"])
                self.sends.append((name, request, sha256(action["wire"].encode()).hexdigest()))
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

    def install(self, name, agent, source, *, per_hour=None):
        root = self.fixture.root / name
        program = root.with_suffix(".py")
        program.write_text(source)
        slot = dict(agent=agent, account="native-" + agent, folder=str(self.fixture.project))
        review = dict(package="test." + name, project=self.project, sha256=sha256(program.read_bytes()).hexdigest(),
                      expires=int(time.time()) + 600, limit=20,
                      targets=[dict(machine=self.machine, slots=[slot])])
        if per_hour is not None:
            review["per_hour"] = per_hour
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
        checks = []

        def mismatch(argv, stdin):
            if argv[1:] == ["extension", "provider", "action", "--json"]:
                checks.append("action")
                return original(argv, stdin)
            self.assertEqual(argv[1:], ["--expect-machine", self.machine, "delivery", "receipt", name, "--json"])
            checks.append("delivery")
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
        self.assertEqual(checks, ["action", "delivery"])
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

    def assert_owner_refusal(self, op, body):
        # A known non-admission or a rejected credential is conclusive.
        # An unknown outcome, timeout or malformed request is not a pass.
        result = self.fixture.custody.run(
            [str(test_pause.HGS), "extension", "provider", op, "--json"],
            env=self.fixture.env, cwd=self.fixture.project, input=json.dumps(body),
            capture_output=True, text=True, timeout=12)
        if result.returncode:
            self.assertEqual(result.returncode, 1)
            self.assertIn(json.loads(result.stderr)["error"], ("authority", "conflict"))
        else:
            self.assertEqual(json.loads(result.stdout)["status"], "refused")

    def test_owner_checks_launch_slot_and_rejects_result_only_grant(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            target, = host.targets
            action = dict(host._owner(self.machine), target=target, slot=0,
                          request=native.uid(), input_sha256="b" * 64)
            self.assert_owner_refusal("start", dict(action, **self.fixture.grant()))
            self.assert_owner_refusal("start", dict(action, target=native.uid().replace("-", "")))
            self.assert_owner_refusal("start", dict(action, request=native.uid(), slot=1))
            self.assertFalse((self.fixture.root / "argv.jsonl").exists())
            self.enqueue_send(host)
            # A second request cannot spend the original slot a second time.
            self.assert_owner_refusal("start", dict(action, request=native.uid()))
            self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)

    def test_owner_can_revoke_between_ticket_and_delivery(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.enqueue_send(host)
            original = host._run
            pending = []

            def revoke_before_send(argv, stdin):
                if "send" in argv:
                    action = json.loads(stdin)
                    lookup = self.lookups[action["request"]]
                    self.assertEqual(self.fixture.cli("receipt", lookup), {"status": "waiting", "active": True})
                    owner = dict(grant=action["grant"], key=action["key"])
                    self.assertEqual(self.fixture.cli("revoke", owner), {"status": "revoked"})
                    pending.append(action)
                return original(argv, stdin)

            with patch.object(host, "_run", revoke_before_send):
                self.pump_until(host, lambda: bool(pending))
            action, = pending
            self.pump_until(host, lambda: host.audit()[-1]["state"] == "refused")
            self.assertEqual(host._status(), "active")
            self.assert_owner_refusal("send", action)
            self.assertFalse(self.fixture.cli("receipt", self.lookups[action["request"]])["active"])
            self.assertFalse((self.fixture.root / "state/input_receipts" / (action["request"] + ".json")).exists())
            self.assertFalse((self.fixture.root / "answers-codex").exists())

    def test_owner_hourly_limit_covers_launch_and_send_together(self):
        with closing(self.install("tally", "codex", TALLY, per_hour=1)) as host:
            self.enqueue_send(host)
            self.pump_until(host, lambda: host.audit()[-1]["state"] == "refused")
            start, message = host.audit()
            self.assertEqual(start["state"], "confirmed")
            self.assertEqual(host._status(), "active")
            # The operator still has 18 effects left in its ordinary budget.
            # The owner's one admission this hour went to the launch.
            self.assertEqual(len(self.sends), 1)
            receipt = self.fixture.cli("receipt", self.lookups[message["request"]])
            self.assertEqual(receipt["status"], "abandoned")
            self.assertFalse((self.fixture.root / "answers-codex").exists())

    def test_owner_rejects_other_live_worker_even_with_matching_wire_guards(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.enqueue_send(host)
            other = self.fixture.launch("codex", "other")
            origin = json.loads(self.fixture.hgs("extension", "provider", "origin", other, "--json"))
            original = host._run
            captured = []

            def hold(argv, stdin):
                if "send" in argv:
                    captured.append(json.loads(stdin))
                    raise TimeoutError("disconnected before owner admission")
                return original(argv, stdin)

            with patch.object(host, "_run", hold):
                self.pump_until(host, lambda: bool(captured))
            action, = captured
            wire = json.loads(action["wire"])
            wire.update(expected_run_id=origin["run_id"], expected_conversation_id=origin["conversation_id"])
            self.assertNotEqual(action["origin"]["launch_id"], origin["launch_id"])
            self.assert_owner_refusal("send", dict(action, origin=origin,
                                                   wire=json.dumps(wire, sort_keys=True, separators=(",", ":"))))
            self.assertFalse((self.fixture.root / "state/input_receipts" / (action["request"] + ".json")).exists())
            self.assertFalse((self.fixture.root / "answers-codex").exists())

    def test_exact_send_recovers_receipt_but_changed_wire_conflicts(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.enqueue_send(host)
            original = host._run
            submitted = []

            def capture(argv, stdin):
                response = original(argv, stdin)
                if "send" in argv:
                    submitted.append((json.loads(stdin), json.loads(response)))
                return response

            with patch.object(host, "_run", capture):
                self.pump_until(host, lambda: bool(submitted))
            action, receipt = submitted[0]
            self.assertEqual(receipt["status"], "submitted")
            self.wait_for_result("codex")
            self.assertEqual(self.fixture.cli("action", self.lookups[action["request"]]), receipt)
            self.assertEqual(self.fixture.cli("send", action), receipt)
            changed = dict(action, wire=action["wire"].replace("Add 19 and 23", "Add 19 and 29"))
            self.assertNotEqual(changed["wire"], action["wire"])
            self.fixture.cli("send", changed, error="conflict")
            self.pump_until(host, lambda: host.step() == {"sum": 42})
            self.wait_for_result("codex")  # Exactly one real terminal input.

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
                    self.assertEqual(reply["digest"], sha256(json.loads(stdin)["wire"].encode()).hexdigest())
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

        issued = []
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            original = host._run

            def interrupt(argv, stdin):
                out = original(argv, stdin)
                if "start" in argv:
                    issued.append((json.loads(stdin), json.loads(out)))
                    raise Interrupted
                return out

            with patch.object(host, "_run", interrupt), self.assertRaises(Interrupted):
                host.pump()

        name, = self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines()
        self.fixture.wait(lambda: self.fixture.binding(name).get("conversation_id"))
        (action, receipt), = issued
        self.assertEqual(receipt["name"], name)
        self.assertEqual(self.fixture.cli("start", action), receipt)
        other = self.fixture.launch("codex", "other")
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            with self.assertRaisesRegex(ValueError, "wrong launch"):
                host.recover_start("a", other)
            # A fresh operator recovers the original launch without a new
            # start request. It must still match the running worker.
            with patch.object(host, "_run", wraps=host._run) as calls:
                host.pump()
                calls.assert_called_once()
                argv, data = calls.call_args.args
                self.assertEqual(argv[1:], ["extension", "provider", "action", "--json"])
                self.assertEqual(json.loads(data), {k: action[k] for k in ("grant", "key", "request", "input_sha256")})
            self.pump_until(host, lambda: host.step() == dict(phase="start", status="confirmed"))
            entry, = host.audit()
            self.assertEqual(entry["name"], name)
            self.assertEqual(entry["request"], self.fixture.binding(name)["launch_id"])
        self.assertCountEqual(self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines(), [name, other])

    def test_manual_start_recovery_needs_both_owner_receipt_and_live_worker(self):
        with closing(self.install("tally", "codex", TALLY)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            original = host._run

            def no_receipt(argv, stdin):
                out = original(argv, stdin)
                return b'{"status":"unknown"}' if "start" in argv or "action" in argv else out

            with patch.object(host, "_run", no_receipt):
                host.pump()
                host.pump()
                name, = self.fixture.t("list-sessions", "-F", "#{session_name}").splitlines()
                self.fixture.wait(lambda: self.fixture.binding(name).get("conversation_id"))
                self.assertEqual(self.fixture.binding(name)["launch_id"], host.audit()[0]["request"])
                with self.assertRaises(ValueError):
                    host.recover_start("a", name)
            self.assertEqual(host.audit()[0]["state"], "unknown")
            # Only when the owner's original settled receipt is readable
            # can the same name be bound and used for further messages.
            host.recover_start("a", name)
            self.assertEqual(host.step(), dict(phase="start", status="confirmed"))
            self.assertEqual(host.step(), dict(phase="send", status="unknown"))
            self.pump_until(host, lambda: host.step() == {"sum": 42})
            self.assertEqual(len(self.sends), 1)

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
