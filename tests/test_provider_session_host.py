"""Private tmux, native owner admission, guarded sends and provider results.

HGS_TEST_BIN=/absolute/path/to/hgs ZERUS_TEST_BWRAP=1 python3 -B tests/test_provider_session_host.py
"""
from contextlib import closing
from hashlib import sha256
import json
import os
import socket
import sqlite3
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

# Some Codex launches expose an empty composer before their first SessionStart.
deferred_start = agent == "codex" and (home / "deferred-start").exists()
assert "HGS_EXPECT_MODEL_SERVER_ROOT_V1" not in os.environ
if agent == "codex" and "HGS_MODEL_SERVER_KEY" in os.environ:
    assert any(a.startswith("model_provider=") for a in args)
elif "--model" in args:
    assert os.environ["HGS_ACCOUNT_ID"] == "native-" + agent

def session_start():
    # Echo argv independently of the approved slot. Some delayed hooks
    # report no model, or a different one from the displayed footer.
    reported = home / "reported-model"
    if reported.exists():
        event("SessionStart", model=reported.read_text(), require_success=True)
    elif agent == "claude" and "ANTHROPIC_MODEL" in os.environ:
        # A model server supplies Claude's model via the native environment.
        event("SessionStart", model=os.environ["ANTHROPIC_MODEL"], require_success=True)
    elif "--model" in args and not deferred_start:
        settings = {}
        if agent == "claude" and "--effort" in args:
            settings["effort"] = {"level": args[args.index("--effort") + 1]}
        if agent == "codex":
            for arg in args:
                if arg.startswith("model_reasoning_effort="):
                    settings["reasoning_effort"] = json.loads(arg.split("=", 1)[1])
        event("SessionStart", model=args[args.index("--model") + 1], require_success=True, **settings)
    else:
        event("SessionStart", require_success=deferred_start)

turn_probe = home / "turn-probe"
if turn_probe.is_dir():
    # Keep one rollout open across the real sender's Enter observation and
    # every hook, including a later turn on the same established conversation.
    import select
    assert agent == "codex" and not deferred_start
    account = pathlib.Path(os.environ.get("CODEX_HOME") or home / ".codex")
    folder = account / "sessions" / datetime.now(timezone.utc).strftime("%Y/%m/%d")
    folder.mkdir(parents=True, exist_ok=True)
    rollout = (folder / ("rollout-" + sid + ".jsonl")).open("x", buffering=1)

    def append(kind, **payload):
        stamp = datetime.now(timezone.utc).isoformat(timespec="microseconds")
        rollout.write(json.dumps(dict(type=kind, timestamp=stamp, payload=payload)) + "\n")

    def hook(kind, **fields):
        event(kind, transcript_path=rollout.name, require_success=True, **fields)

    def begin_turn(text):
        turn_id = str(uuid.uuid4())
        append("event_msg", type="task_started", turn_id=turn_id)
        hook("UserPromptSubmit", turn_id=turn_id, prompt=text)
        append("response_item", type="message", role="user", content=[dict(type="input_text", text=text)])
        append("event_msg", type="user_message", message=text)
        return turn_id

    def checkpoint(stage):
        marker = turn_probe / stage
        marker.touch()
        deadline = time.monotonic() + 30
        while marker.exists():
            if time.monotonic() >= deadline:
                raise TimeoutError(stage)
            if select.select([0], [], [], .01)[0]:
                if stage == "working" and (turn_probe / "record").exists():
                    with (turn_probe / "keys").open("ab") as keys:
                        keys.write(os.read(0, 4096))
                    continue
                raise AssertionError("unexpected terminal input")

    append("session_meta", id=sid)
    hook("SessionStart")
elif not deferred_start:
    session_start()
first = True

def prompt(text=""):
    marker = "❯ " if agent == "claude" else "› "
    shown = marker + text
    if agent == "kimi":
        shown = f" ╭──────────────────╮\r\n │ > {text:<14} │\r\n ╰──────────────────╯\x1b[2;{len(text)+6}H"
    footer = home / "model-footer"
    if agent == "codex" and not text and footer.exists():
        size = os.get_terminal_size(0)
        row = size.lines - 3
        folder = "/project" if "HGS_MODEL_SERVER_KEY" in os.environ else "/fixture"
        shown = (f"\x1b[{row};1H\x1b[48;5;234m› " + " " * (size.columns - 6)
                 + f"\x1b[{row+1};1H   \x1b[49m\x1b[{row+2};1H  " + footer.read_text()
                 + f" · {folder}\x1b[{row+3};1H  ? for shortcuts\x1b[{row};3H")
    if agent == "claude" and text:
        rule = "─" * os.get_terminal_size(0).columns
        shown = f"{rule}\r\n{shown}\r\n{rule}\r\n  paste again to expand\x1b[2;{len(shown)+1}H"
    os.write(1, ("\x1b[?2004h\x1b[2J\x1b[H" + shown).encode())

tty.setraw(0)
prompt(os.environ.get("ZERUS_FIXTURE_DRAFT", ""))
pending = b""
turn = 0
sys.stdin = iter(lambda: os.read(0, 4096), b"")
'''

QUESTION = "Classify plum as fruit (1) or vegetable (2)"
BRIEF = "Контекст " + "каталог " * 60
BRIEF += "a" * (1024 - len((BRIEF + QUESTION).encode())) + QUESTION
ANSWER = '    value = ' + repr({"Add 19 and 23": 42, QUESTION: 1, BRIEF: 1}) + '[item]'

PROBE = r'''
    if not pending and line == b"f" and agent == "codex":
        prompt()
        continue
    if not pending and line in (b"m", b"e") and agent == "claude" and "--model" in args:
        model = args[args.index("--model") + 1]
        if line == b"e":
            # The last assistant turn predates a same-model switch. Without
            # an effort timestamp, inspect can keep reporting the old level.
            with (home / "history" / (sid + ".jsonl")).open("a") as transcript:
                transcript.write(json.dumps(dict(type="assistant", sessionId=sid, requestedModel=model,
                                                 effort="high", message=dict(model=model, content=[]))) + "\n")
        change = dict(to_model="claude-other") if line == b"m" else dict(to_model=model, effort={"level": "low"})
        event("PostModelSwitch", from_model=model, source="auto", require_success=True, **change)
        prompt()
        continue
    # A single typed character can win the race with a guarded send.
    if not pending and line == b"d":
        prompt("existing draft")
        continue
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
    if turn_probe.is_dir():
        original_turn = begin_turn(text)
        checkpoint("working")
        append("event_msg", type="task_complete", turn_id=original_turn)
        checkpoint("before-stop")
        hook("Stop", turn_id=original_turn, last_assistant_message="OK")
        checkpoint("idle")
        begin_turn(text)  # A manual repeat has the same text and a new native turn.
        (turn_probe / "repeat").touch()
        continue
    if deferred_start:
        if first:
            session_start()
            first = False
        event("UserPromptSubmit", prompt=text, require_success=True)
    if agent == "kimi":
        turn += 1
        event("UserPromptSubmit", agent_id="main", prompt=text, require_success=True)
        event("TurnStarted", agent_id="main", turn_id=turn, origin_kind="user", prompt=text, require_success=True)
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
    # A fixture can read or answer while the sender is publishing evidence.
    # Retry only the idempotent ticket calls on transient caller refusal.
    def ticket_call(op, body):
        for delay in (0, .1, .3):
            time.sleep(delay)
            reply = subprocess.run([__CLI__, "extension", "provider", op, "--json"],
                                   input=json.dumps(body), text=True, capture_output=True, timeout=10)
            if not reply.returncode or (reply.stdout or reply.stderr).strip() != '{"error":"%s"}' % op:
                break
        return reply

    result = dict(ticket=ticket, value=value)
    if 'You may add a "text" field' in text:
        result["text"] = "One stone inside the ripe fruit."
    if "hgs extension provider assignment --json" in text:
        from hashlib import sha256
        assignment = ticket_call("assignment", dict(ticket=ticket))
        assignment.check_returncode()
        payload = json.loads(assignment.stdout)
        document = payload["document"]
        assert payload == dict(document=document, document_sha256=sha256(document.encode()).hexdigest())
        assert payload["document_sha256"] in text
        result["document"] = document[::-1]
    submission = ticket_call("result", result)
    if deferred_start:
        event("Stop", require_success=True, last_assistant_message="OK")
        prompt()
    if agent == "kimi":
        event("Stop", agent_id="main", turn_id=turn, require_success=True, last_assistant_message="OK")
        prompt()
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
        startup = 'event("SessionStart")\n' + loop
        self.assertIn(startup, test_pause.AGENT)
        agent = test_pause.AGENT.replace(startup, TERMINAL + loop, 1)
        # test_pause normally replaces history on every hook. Preserve the
        # earlier assistant turn when changing effort without changing model.
        reset = '    path.write_text(json.dumps({"session_id": sid})'
        self.assertEqual(agent.count(reset), 1)
        agent = agent.replace(reset, '    if kind != "PostModelSwitch":\n    ' + reset)
        with patch.object(test_pause, "AGENT", agent), patch.object(native, "PROBE", PROBE):
            fixture.setUp()
        self.addCleanup(fixture.tearDown)
        self.machine = json.loads(fixture.hgs("graph", "snapshot", "--json"))["machine_id"]
        self.project = native.uid()
        with patch.object(sys, "path", [str(test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab.session_host import Host

        self.Host = Host
        self.sends = []
        self.first_queries = []
        self.lookups = {}
        self.calls = []
        self.admissions = {}
        self.deferred_starts = {}

        def run(host, argv, stdin):
            self.assertEqual(str(argv[0]), str(test_pause.HGS))
            # The operator must never fall back to raw launch or delivery,
            # even if it runs on the same machine as the owner.
            self.assertNotIn("--launch-id", argv)
            if "first" in argv:
                self.assertEqual(argv[1:], ["extension", "provider", "first", "--json"])
                query = json.loads(stdin)
                binding = fixture.binding(query["name"])
                self.assertEqual(query, dict(name=binding["name"], session_id=binding["session_id"]))
                self.assertEqual(binding["agent"], "codex")
                # SessionStart may have raced the earlier inspect. Only an
                # actual deferred start can yield a provisional origin.
                if (fixture.root / "deferred-start").exists():
                    self.assertFalse(binding.get("conversation_id"))
                    self.first_queries.append(query)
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
                slot = host.targets[action["target"]]["slots"][action["slot"]]
                # Only the approved slot chooses a server. An action can
                # require an observed model but cannot supply a new route.
                self.assertNotIn("server", action)
                self.assertNotIn("expected_server", action)
                for setting in ("model", "effort"):
                    if setting in slot:
                        self.assertEqual(action["expected_" + setting], slot[setting])
                    else:
                        self.assertNotIn("expected_" + setting, action)
                request = action["request"]
                self.assertNotIn(request, self.admissions)
                if request in self.deferred_starts:
                    self.assertEqual(self.deferred_starts[request], sha256(stdin).digest())
                self.admissions[request] = (host.generation, op, action["input_sha256"])
            if "send" in argv:
                data = json.loads(action["wire"])
                name = action["origin"]["name"]
                binding = fixture.binding(name)
                self.assertEqual(data["request_id"], request)
                self.assertEqual(action["input_sha256"], self.lookups[request]["input_sha256"])
                self.assertEqual(data["expected_run_id"], binding["run_id"])
                conversation = binding.get("conversation_id") or ""
                self.assertEqual(action["origin"]["conversation_id"], conversation)
                self.assertEqual(data["expected_conversation_id"], conversation)
                self.assertIs(data["only_when_idle"], bool(conversation))
                if not conversation:
                    self.assertTrue((fixture.root / "deferred-start").exists())
                    self.assertEqual(binding["agent"], "codex")
                self.assertNotIn(self.lookups[request]["key"], data["text"])
                self.sends.append((name, request, sha256(action["wire"].encode()).hexdigest()))
            if "expect" in argv:
                lookup = json.loads(stdin)
                del lookup["origin"]
                if "result_text_bytes" in lookup:
                    self.assertEqual(lookup.pop("result_text_bytes"), 384)
                lookup.pop("document", None)
                if "result_document_bytes" in lookup:
                    self.assertEqual(lookup.pop("result_document_bytes"), 65536)
                self.lookups[lookup["request"]] = lookup
            output = fixture.custody.run(argv, env=fixture.env, cwd=fixture.project, input=stdin or b"",
                                         capture_output=True, timeout=20, check=True).stdout
            if "start" in argv and json.loads(output) == dict(status="busy", owner=self.machine, request=request):
                # This exact direct reply proves no admission. The next
                # attempt must submit the identical request to the owner.
                self.deferred_starts[request] = sha256(stdin).digest()
                del self.admissions[request]
            return output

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

    def install(self, name, agent, source, *, per_hour=None, existing=None, model=None, effort=None, server=None,
                interrupt=False):
        root = self.fixture.root / name
        program = root.with_suffix(".py")
        slot = dict(agent=agent, folder=str(self.fixture.project))
        if interrupt:
            slot["interrupt"] = True
            source = ('# zerus-provider: {"id":"test.' + name + '","name":"Probe","api":"provider.session/1",'
                      '"targets":"1","interrupt":"1"}\n' + source)
        program.write_text(source)
        if server is None:
            slot["account"] = "native-" + agent
        else:
            slot["server"] = server
        if model is not None:
            slot["model"] = model
        if effort is not None:
            slot["effort"] = effort
        if existing is not None:
            slot["existing"] = existing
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

    def check_model_launch(self, name, agent, model, effort=None):
        binding = self.fixture.binding(name)
        launches = (self.fixture.root / "argv.jsonl").read_text().splitlines()
        launch, = (r for r in map(json.loads, launches) if r["hgs_session_id"] == binding["session_id"])
        self.assertEqual(launch["agent"], agent)
        args = launch["argv"]
        self.assertNotIn("--account", args)  # Account is a Zerus flag, never forwarded to the agent.
        self.assertNotIn("-m", args)
        self.assertFalse(any(arg.startswith("--model=") for arg in args))
        self.assertEqual(args.count("--model"), int(model is not None))
        if model is not None:
            self.assertEqual(args[args.index("--model") + 1], model)
        # Check native argument boundaries and quoting, including default omission.
        self.assertFalse(any(arg.startswith("--effort=") for arg in args))
        self.assertEqual(args.count("--effort"), int(effort is not None and agent == "claude"))
        if effort is not None and agent == "claude":
            self.assertEqual(args[args.index("--effort") + 1], effort)
        configs = [i for i, arg in enumerate(args) if "model_reasoning_effort" in arg]
        if effort is not None and agent == "codex":
            index, = configs
            self.assertEqual(args[index-1:index+1], ["-c", f'model_reasoning_effort="{effort}"'])
        else:
            self.assertFalse(configs)
        info = json.loads(self.fixture.hgs("inspect", name, "--summary"))
        self.assertEqual(info["account_id"], "native-" + agent)
        self.assertEqual(info["session_id"], binding["session_id"])
        if effort is not None:
            self.assertEqual(info["effort"], effort)
        return info["model"]

    def test_owner_launch_model_and_account_survive_reopen_and_explicit_results(self):
        self.check_launch_and_reopen(effort=None)

    def test_owner_launch_effort_survives_reopen_and_explicit_results(self):
        self.check_launch_and_reopen(effort="high")

    def test_owner_requires_the_approved_effort_before_spending_a_launch(self):
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol", effort="high")) as host:
            target, = host.targets
            action = dict(host._owner(self.machine), target=target, slot=0, input_sha256="b" * 64)
            for fields in (dict(expected_model="gpt-6.1-sol"), dict(expected_effort="high"),
                           dict(expected_model="gpt-6.1-sol", expected_effort="low")):
                body = dict(action, request=native.uid(), **fields)
                self.assertEqual(self.fixture.cli("start", body), {"status": "refused"})
                changed = dict(body, expected_model="gpt-6.1-sol", expected_effort="high")
                self.fixture.cli("start", changed, error="conflict")
            self.assertFalse((self.fixture.root / "argv.jsonl").exists())
            self.enqueue_send(host)
            self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)

    def check_launch_and_reopen(self, effort):
        for name, agent, model, source, answer, expected in (
                ("tally", "codex", "gpt-6.1-" + "x" * 112, TALLY, 42, {"sum": 42}),
                ("catalog", "claude", "claude-fixture_A.2", CATALOG, 1, {"plum": "fruit"})):
            with self.subTest(agent=agent):
                with closing(self.install(name, agent, source, model=model, effort=effort)) as host:
                    self.enqueue_send(host)
                    worker = host.audit()[0]["name"]
                    self.assertEqual(self.check_model_launch(worker, agent, model, effort), model)
                with closing(self.Host(self.fixture.root / name, cli=test_pause.HGS)) as host:
                    self.pump_until(host, lambda: host.step() == expected)
                    self.wait_for_result(agent)
                    request = host.audit()[-1]["request"]
                    self.assertEqual(self.fixture.cli("receipt", self.lookups[request]),
                                     dict(status="confirmed", active=True, value=answer))
                    self.assertEqual(host.audit()[-1]["delivery"], "submitted")
                    self.assertEqual(self.check_model_launch(worker, agent, model, effort), model)
                    self.assertEqual(host.step(), expected)
        self.assertEqual(len(self.sends), 2)

    def test_reported_model_must_match_the_launch_slot_before_work(self):
        (self.fixture.root / "reported-model").write_text("different-model")
        with closing(self.install("tally", "codex", TALLY, model="approved-model")) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            self.pump_until(host, lambda: host.step() == dict(phase="start", status="refused"))
            launch, = host.audit()
            self.assertEqual(self.check_model_launch(launch["name"], "codex", "approved-model"), "different-model")
            self.assertFalse(self.lookups or self.sends)

    def test_agent_argv_cannot_supply_missing_effort_evidence(self):
        # A model-only hook reports the expected model but no effort.
        (self.fixture.root / "reported-model").write_text("claude-approved")
        with closing(self.install("tally", "claude", TALLY, model="claude-approved", effort="high")) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            host.pump()
            with host.db:
                host.db.execute("UPDATE effects SET stamp=stamp-60 WHERE op='start'")
            self.pump_until(host, lambda: host.step() == dict(phase="start", status="refused"))
            launch, = host.audit()
            observed = json.loads(self.fixture.hgs("inspect", launch["name"], "--summary"))
            self.assertEqual(observed["model"], "claude-approved")
            self.assertFalse(observed.get("effort"))
            self.assertFalse(self.lookups or self.sends)

    def switch_claude_model(self, name):
        before = json.loads(self.fixture.hgs("extension", "provider", "origin", name, "--json"))
        self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "m")
        self.fixture.wait(lambda: self.fixture.binding(name).get("model") == "claude-other")
        after = json.loads(self.fixture.hgs("extension", "provider", "origin", name, "--json"))
        self.assertEqual(before, after)  # Same launch, process, run and conversation.

    def test_changed_model_declines_work_before_requesting_a_ticket(self):
        with closing(self.install("tally", "claude", TALLY, model="claude-approved")) as host:
            job = self.enqueue_send(host)
            self.switch_claude_model(host.audit()[0]["name"])
            host.pump()
            self.assertEqual(host.connect(host.generation)(dict(op="receipt", request=job)),
                             dict(status="refused", reason="stale"))
            self.assertFalse(self.lookups or self.sends)

    def check_model_switch_after_ticket(self, host, agent, switch):
        job = self.enqueue_send(host)
        worker = host.audit()[0]["name"]
        original = host._run

        def change_after_expect(argv, stdin):
            output = original(argv, stdin)
            if "expect" in argv:
                switch(worker)
            return output

        with patch.object(host, "_run", change_after_expect):
            host.pump()
        self.assertEqual(host.connect(host.generation)(dict(op="receipt", request=job)),
                         dict(status="refused", reason="stale"))
        (_, request, _), = self.sends  # One guarded owner call. Nothing reached native input.
        lookup = self.lookups[request]
        self.assertEqual(self.fixture.cli("action", lookup), {"status": "refused"})
        self.assertEqual(self.fixture.cli("receipt", lookup), dict(status="abandoned", active=False, late=None))
        self.assertFalse((self.fixture.root / "state/input_receipts" / (request + ".json")).exists())
        self.assertFalse((self.fixture.root / ("answers-" + agent)).exists())

    def test_owner_rechecks_model_if_it_changes_after_the_ticket(self):
        with closing(self.install("tally", "claude", TALLY, model="claude-approved")) as host:
            self.check_model_switch_after_ticket(host, "claude", self.switch_claude_model)

    def switch_claude_effort(self, name):
        self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "e")
        self.fixture.wait(lambda: self.fixture.binding(name).get("effort") == "low")
        observed = json.loads(self.fixture.hgs("inspect", name, "--summary"))
        self.assertEqual((observed["model"], observed["effort"]), ("claude-approved", "low"))

    def test_changed_effort_declines_work_before_requesting_a_ticket(self):
        with closing(self.install("tally", "claude", TALLY, model="claude-approved", effort="high")) as host:
            job = self.enqueue_send(host)
            self.switch_claude_effort(host.audit()[0]["name"])
            host.pump()
            self.assertEqual(host.connect(host.generation)(dict(op="receipt", request=job)),
                             dict(status="refused", reason="stale"))
            self.assertFalse(self.lookups or self.sends)

    def test_owner_rechecks_claude_effort_if_it_changes_after_the_ticket(self):
        with closing(self.install("tally", "claude", TALLY, model="claude-approved", effort="high")) as host:
            self.check_model_switch_after_ticket(host, "claude", self.switch_claude_effort)

    def codex_footer(self):
        catalog = self.fixture.root / ".codex"
        catalog.mkdir(exist_ok=True)
        models = [dict(slug=label.lower(), display_name=label, supported_reasoning_levels=[
            dict(effort="high"), dict(effort="low")]) for label in ("GPT-6.1-Sol", "GPT-6.1-Astra")]
        (catalog / "models_cache.json").write_text(json.dumps(dict(models=models)))
        (self.fixture.root / "model-footer").write_text("GPT-6.1-Sol high")

    def switch_codex_footer(self, name):
        (self.fixture.root / "model-footer").write_text("GPT-6.1-Astra low")
        self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "f")
        self.fixture.wait(lambda: json.loads(self.fixture.hgs("inspect", name, "--summary"))["model"]
                          == "gpt-6.1-astra")

    def test_first_codex_job_uses_observed_model_before_session_start(self):
        self.check_deferred_codex(effort=None)

    def test_first_codex_job_uses_observed_effort_before_session_start(self):
        self.check_deferred_codex(effort="high")

    def deferred_server_tally(self, model="fixture/codex:7b", footer="fixture/codex:7b default"):
        sock = self.enterContext(socket.socket())
        sock.bind(("127.0.0.1", 0))
        root = f"http://127.0.0.1:{sock.getsockname()[1]}"
        path = self.fixture.root / "cfg/model-servers.json"
        path.touch(mode=0o600)
        path.write_text(json.dumps(dict(version=1, servers=[dict(name="lab", kind="openai", base_url=root)])))
        self.fixture.env["HGS_MODEL_SERVERS_PREVIEW"] = "1"
        (self.fixture.root / "deferred-start").touch()
        (self.fixture.root / "model-footer").write_text(footer)
        return self.install("tally", "codex", TALLY, model=model, server=dict(name="lab", root=root))

    def test_first_codex_server_job_uses_exact_footer_before_session_start(self):
        self.check_deferred_server("fixture/codex:7b", "fixture/codex:7b default")

    def test_codex_server_recognizes_hyphenated_gpt_footer(self):
        self.check_deferred_server("gpt-6.1-sol", "GPT-6.1-Sol high", changed="GPT-6.1-Astra high")

    def test_codex_server_recognizes_spaced_gpt_footer(self):
        self.check_deferred_server("gpt-6.1-sol", "GPT-6.1 Sol high", changed="GPT-6.1 Astra high")

    def check_deferred_server(self, model, footer, *, changed=None):
        with closing(self.deferred_server_tally(model, footer)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            self.pump_until(host, lambda: bool(self.first_queries))
            name = self.first_queries[0]["name"]
            original = self.fixture.binding(name)
            self.assertFalse(original.get("conversation_id") or original.get("model"))
            self.assertEqual(original["model_server"]["model"], model)
            observed = json.loads(self.fixture.hgs("inspect", name, "--skip-processes", "--after", str(2**63 - 1)))
            self.assertTrue(observed["first_message_can_send"])
            self.assertEqual(observed["model"], model)
            self.pump_until(host, lambda: host.step() == dict(phase="start", status="confirmed"))
            self.assertEqual(host.step(), dict(phase="send", status="unknown"))
            job = self.calls[-1]
            if changed:
                # The delayed hook confirms the original model. It must not
                # mask a later change made entirely in the terminal.
                (self.fixture.root / "reported-model").write_text(model)
            self.check_deferred_delivery(host, job, original, reported=model if changed else "")
            if changed:
                (self.fixture.root / "model-footer").write_text(changed)
                self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "f")
                self.fixture.wait(lambda: changed in self.fixture.t("capture-pane", "-p", "-t", "=" + name + ":"))
                port = host.connect(host.generation)
                stale = dict(job, id="d", text=QUESTION)
                self.assertEqual(port(stale), dict(status="unknown"))
                host.pump()
                self.assertEqual(port(dict(op="receipt", request=stale)), dict(status="refused", reason="stale"))
                self.assertEqual((len(self.lookups), len(self.sends)), (2, 2))
                self.wait_for_result("codex", count=2)

    def test_first_codex_server_job_refuses_changed_footer_after_ticket(self):
        def switch(name):
            # The empty composer still matches after a case-only change.
            # The owner must compare the exact displayed server model ID.
            changed = "fixture/Codex:7b"
            (self.fixture.root / "model-footer").write_text(changed + " default")
            self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "f")
            self.fixture.wait(lambda: json.loads(self.fixture.hgs("inspect", name, "--summary"))["model"] == changed)

        with closing(self.deferred_server_tally()) as host:
            self.check_model_switch_after_ticket(host, "codex", switch)
            record = self.fixture.binding(host.audit()[0]["name"])
            self.assertFalse(record.get("conversation_id") or record.get("model"))

    def check_deferred_codex(self, effort):
        (self.fixture.root / "deferred-start").touch()
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol", effort=effort)) as host:
            job = self.enqueue_send(host)
            name = host.audit()[0]["name"]
            original = self.fixture.binding(name)
            self.assertFalse(original.get("conversation_id") or original.get("model"))
            self.assertFalse(original.get("effort"))
            self.assertEqual(self.check_model_launch(name, "codex", "gpt-6.1-sol", effort), "gpt-6.1-sol")
            self.check_deferred_delivery(host, job, original)

    def check_deferred_delivery(self, host, job, original, *, reported=""):
        self.pump_until(host, lambda: host.step() == {"sum": 42})
        self.wait_for_result("codex")
        (_, request, _), = self.sends
        reply = self.fixture.cli("receipt", self.lookups[request])
        self.assertEqual((reply["status"], reply["value"]), ("confirmed", 42))
        self.assertEqual(reply["origin"]["run_id"], original["run_id"])
        self.assertTrue(reply["origin"]["conversation_id"])
        # Recheck the same footer on the now conversation-bound message,
        # including when SessionStart gave no model of its own.
        self.assertEqual(self.fixture.binding(original["name"]).get("model") or "", reported)
        port = host.connect(host.generation)
        follow = dict(job, id="c", text=QUESTION)
        self.assertEqual(port(follow), dict(status="unknown"))
        query = dict(op="receipt", request=follow)
        self.pump_until(host, lambda: port(query) == dict(status="confirmed", result=1))
        self.wait_for_result("codex", count=2)
        self.assertEqual(len(self.sends), 2)

    def switch_codex_effort(self, name):
        (self.fixture.root / "model-footer").write_text("GPT-6.1-Sol low")
        self.fixture.t("send-keys", "-t", "=" + name + ":", "-l", "f")
        self.fixture.wait(lambda: json.loads(self.fixture.hgs("inspect", name, "--summary")).get("effort") == "low")
        self.assertEqual(json.loads(self.fixture.hgs("inspect", name, "--summary"))["model"], "gpt-6.1-sol")

    def test_owner_rechecks_codex_effort_when_the_footer_changes_after_the_ticket(self):
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol", effort="high")) as host:
            self.check_model_switch_after_ticket(host, "codex", self.switch_codex_effort)
            self.assertEqual(self.fixture.binding(host.audit()[0]["name"])["effort"], "high")

    def test_first_codex_job_refuses_changed_footer_effort_after_ticket(self):
        (self.fixture.root / "deferred-start").touch()
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol", effort="high")) as host:
            self.check_model_switch_after_ticket(host, "codex", self.switch_codex_effort)

    def test_missing_codex_model_waits_but_no_input_can_bootstrap_it(self):
        (self.fixture.root / "deferred-start").touch()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol")) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            self.pump_until(host, lambda: bool(self.first_queries))
            launch, = host.audit()
            self.assertEqual(launch["state"], "launched")
            with host.db:
                host.db.execute("UPDATE effects SET stamp=stamp-60 WHERE request=?", (launch["request"],))
            self.pump_until(host, lambda: host.step() == dict(phase="start", status="refused"))
            self.assertEqual(host.audit()[0]["problem"], "model_unconfirmed")
            self.assertFalse(self.lookups or self.sends)

    def test_matching_footer_cannot_override_conflicting_session_start(self):
        (self.fixture.root / "deferred-start").touch()
        (self.fixture.root / "reported-model").write_text("gpt-6.1-astra")
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol")) as host:
            job = self.enqueue_send(host)
            self.pump_until(host, lambda: host.step() == {"sum": 42})
            self.wait_for_result("codex")
            worker = host.audit()[0]["name"]
            self.assertEqual(self.fixture.binding(worker)["model"], "gpt-6.1-astra")
            self.assertEqual(self.check_model_launch(worker, "codex", "gpt-6.1-sol"), "gpt-6.1-sol")
            port = host.connect(host.generation)
            follow = dict(job, id="c", text=QUESTION)
            self.assertEqual(port(follow), dict(status="unknown"))
            host.pump()
            self.assertEqual(port(dict(op="receipt", request=follow)), dict(status="refused", reason="stale"))
            _, (_, request, _) = self.sends
            self.assertEqual(self.fixture.cli("action", self.lookups[request]), {"status": "refused"})
            self.assertFalse((self.fixture.root / "state/input_receipts" / (request + ".json")).exists())
            self.wait_for_result("codex", count=1)

    def test_first_codex_job_refuses_changed_footer_after_ticket(self):
        (self.fixture.root / "deferred-start").touch()
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol")) as host:
            self.check_model_switch_after_ticket(host, "codex", self.switch_codex_footer)

    def test_owner_rechecks_codex_footer_even_if_the_startup_model_still_matches(self):
        self.codex_footer()
        with closing(self.install("tally", "codex", TALLY, model="gpt-6.1-sol")) as host:
            self.check_model_switch_after_ticket(host, "codex", self.switch_codex_footer)
            self.assertEqual(self.fixture.binding(host.audit()[0]["name"])["model"], "gpt-6.1-sol")

    def test_long_catalog_instruction_round_trips_as_one_exact_native_input(self):
        header = '# zerus-provider: {"id":"test.catalog","name":"Catalog","api":"provider.session/1",' \
                 '"targets":"1","maxTextBytes":"1024"}\n'
        source = header + CATALOG.replace('f"Classify {fruit} as fruit (1) or vegetable (2)"', repr(BRIEF))
        with closing(self.install("catalog", "claude", source)) as host:
            request = self.enqueue_send(host)
            self.assertEqual(len(request["text"].encode()), 1024)
            self.check_recovery(host, request, {"plum": "fruit"})
            self.wait_for_result("claude")
            self.assertEqual(len(self.sends), 1)

    def test_assignment_and_reply_documents_round_trip_outside_terminal_input(self):
        header = '# zerus-provider: {"id":"test.tally","name":"Tally","api":"provider.session/1",' \
                 '"targets":"1","maxTextBytes":"1024","resultTextBytes":"384","documentBytes":"65536"}\n'
        source = header + TALLY.replace('text="Add 19 and 23"', r'''
            text="Add 19 and 23", document='Task\t"pear"\n🍐' * 4096, resultDocumentBytes=65536''').replace(
            'return {"sum": reply["result"]}', '''assert reply["resultDocument"] == request["document"][::-1]
        return {"sum": reply["result"], "digest": reply["resultDocumentSha256"]}''')
        with closing(self.install("tally", "claude", source)) as first:
            request = self.enqueue_send(first)
            self.assertEqual(len(request["document"].encode()), 65536)
            self.lose_send_reply(first)
            self.wait_for_result("claude")
            (_, message, _), = self.sends
            receipt = self.fixture.root / "state/input_receipts" / (message + ".json")
            wire = json.loads(receipt.read_bytes())["submitted_text"]
            self.assertLess(wire.index("hgs extension provider assignment --json"),
                            wire.index("hgs extension provider result --json"))
            self.assertNotIn("pear", wire)
            self.assertLess(len(wire.encode()), 4096)
            reply = request["document"][::-1]
            digest = sha256(reply.encode()).hexdigest()
            lookup = self.lookups[message]
            self.assertEqual(self.fixture.cli("receipt", lookup),
                             dict(status="confirmed", active=True, value=42, document=reply, document_sha256=digest))
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            self.check_recovery(host, request, dict(sum=42, digest=digest))
            self.assertNotIn("document", self.fixture.cli("receipt", lookup))
            self.assertEqual(host.db.execute("SELECT COUNT(*) FROM session_documents").fetchone()[0], 0)
            self.assertEqual(len(self.sends), 1)

    def test_session_events_replay_the_first_turn_and_signal_a_retention_gap(self):
        (self.fixture.root / "deferred-start").touch()
        source = 'API = {"session.events": 1}\n' + TALLY.replace('    if not path.exists():', '''
    if not path.exists():
        assert call({"op": "events", "after": 0}) == dict(events=[], cursor=0, gap=False)''')
        with closing(self.install("tally", "codex", source)) as host:
            send = self.enqueue_send(host)
            handle = send["session"]
            port = host.connect(host.generation)
            self.assertEqual(port(dict(op="snapshot")), dict(cursor=1, sessions=[
                dict(handle=handle, active="b", source="pending", last=None)]))
            self.pump_until(host, lambda: host.step() == {"sum": 42})
            self.wait_for_result("codex")

            def poll():
                with host.db:
                    host.db.execute("UPDATE event_sources SET checked=0")
                host.pump()
                return port(dict(op="snapshot"))

            # The first result pins the conversation. The private baseline
            # taken at acquisition still covers its prompt and Stop hooks.
            self.assertEqual(poll(), dict(cursor=5, sessions=[
                dict(handle=handle, active=None, source="available", last="turn_ended")]))
            expected = [dict(seq=i, kind=kind, session=handle, id=effect) for i, (kind, effect) in enumerate((
                ("start", "a"), ("send", "b"), ("result", "b"), ("turn_started", None), ("turn_ended", None)), 1)]
            for after in (0, 3, 5):
                # Only operator sequence numbers and opaque handles reach the guest.
                self.assertEqual(port(dict(op="events", after=after)),
                                 dict(events=expected[after:], cursor=5, gap=False))

            # Simulate Activity retention overtaking the private source cursor.
            path = self.fixture.root / "state/events.sqlite3"
            with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db, db:
                db.execute("INSERT INTO events(payload) VALUES('{}'),('{}')")
                db.execute("DELETE FROM events WHERE seq < (SELECT max(seq) FROM events)")
            snapshot = poll()
            self.assertEqual(port(dict(op="events", after=5)), {"gap": True})
            self.assertGreater(snapshot["cursor"], 5)
            self.assertEqual(port(dict(op="events", after=snapshot["cursor"])),
                             dict(events=[], cursor=snapshot["cursor"], gap=False))
            self.assertEqual(len(self.sends), 1)

    def catalog_with_reasons(self):
        header = '# zerus-provider: {"id":"test.catalog","name":"Catalog","api":"provider.session/1",' \
                 '"targets":"1","resultTextBytes":"384"}\n'
        return header + CATALOG.replace('text=f"Classify', 'resultTextBytes=384, text=f"Classify').replace(
            'return {fruit:', 'return {"reason": reply["resultText"], fruit:')

    def test_catalog_collects_a_classification_reason_on_the_original_ticket(self):
        with closing(self.install("catalog", "claude", self.catalog_with_reasons())) as first:
            request = self.enqueue_send(first)
            self.assertEqual(request["resultTextBytes"], 384)
            self.pump_until(first, lambda: len(self.sends) == 1)
            self.wait_for_result("claude")
        # A fresh operator can collect the authentic explanation without a second input.
        with closing(self.Host(self.fixture.root / "catalog", cli=test_pause.HGS)) as host:
            reason = "One stone inside the ripe fruit."
            self.check_recovery(host, request, {"plum": "fruit", "reason": reason})
            self.assertEqual(len(self.sends), 1)
            self.assertNotIn(reason, json.dumps(host.audit()))
            self.assertNotIn("text", self.fixture.cli("receipt", next(iter(self.lookups.values()))))
            self.assertEqual(host.db.execute("SELECT COUNT(result_text) FROM effects").fetchone()[0], 0)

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

    def wait_for_result(self, agent, count=1):
        log = self.fixture.root / ("answers-" + agent)
        self.fixture.wait(lambda: log.exists() and log.read_text().count("\n") >= count)
        answers = list(map(json.loads, log.read_text().splitlines()))
        self.assertEqual(len(answers), count)
        for rc, out, err in answers:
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

    def existing(self, agent):
        name = self.fixture.launch(agent, "chosen")
        return json.loads(self.fixture.hgs("extension", "provider", "origin", name, "--json"))

    def assert_owner_wire_error(self, operation, raw, expected):
        response = self.fixture.custody.run(
            [str(test_pause.HGS), "extension", "provider", operation, "--json"],
            env=self.fixture.env, cwd=self.fixture.project, input=raw,
            capture_output=True, text=True, timeout=12)
        self.assertEqual((response.returncode, response.stdout), (1, ""))
        self.assertEqual(json.loads(response.stderr), expected)

    @staticmethod
    def interrupt_request(query, proof):
        body = {k: query[k] for k in ("grant", "key", "target", "slot", "origin")}
        wire = dict(send=query["request"], input_sha256=query["input_sha256"], turn=proof)
        return dict(body, wire=json.dumps(wire), request=native.uid(), input_sha256="d" * 64)

    def test_one_provider_escape_survives_a_lost_settlement_and_revoke(self):
        probe = self.fixture.root / "turn-probe"
        probe.mkdir()
        (probe / "record").touch()
        origin = self.existing("codex")
        read = self.fixture.cli
        with closing(self.install("tally", "codex", TALLY, existing=origin, interrupt=True)) as host:
            target, = host.targets
            self.enqueue_send(host)
            self.pump_until(host, lambda: bool(self.sends))
            (_, send, _), = self.sends
            self.fixture.wait((probe / "working").exists)
            query = dict(self.lookups[send], owner=self.machine, target=target, slot=0, origin=origin)
            proof = read("turn", query)["turn"]
            stop = self.interrupt_request(query, proof)
            intent = json.loads(stop["wire"])
            for change in (dict(turn="f"*64), dict(send=native.uid()), dict(input_sha256="0"*64),
                           dict(extra=True)):
                denied = dict(stop, wire=json.dumps(dict(intent, **change)), request=native.uid())
                self.assertEqual(read("interrupt", denied), {"status": "refused"})
            self.assertFalse((probe / "keys").exists())
            expected = dict(status="submitted", owner=self.machine, request=stop["request"], send=send, turn=proof)
            self.assertEqual(read("interrupt", stop), expected)
            keys = probe / "keys"
            self.fixture.wait(lambda: keys.exists() and keys.stat().st_size)
            self.assertEqual(read("interrupt", stop), expected)
            read("interrupt", dict(stop, wire=stop["wire"] + " "), error="conflict")
            lookup = {k: stop[k] for k in ("grant", "key", "request", "input_sha256")}
            # Simulate the issuer exiting between its native receipt and
            # the owner ledger commit. Neither a new UUID nor a lost
            # reply should allow another keystroke.
            with closing(sqlite3.connect(self.fixture.root / "state/provider-inbox-v1/results.sqlite3")) as db:
                db.execute("UPDATE admissions SET outcome=NULL WHERE request=?", (stop["request"],))
                db.commit()
                self.assertEqual(read("interrupt", dict(stop, request=native.uid())), {"status": "refused"})
                self.assertEqual(read("action", lookup), expected)
                self.assertEqual(db.execute("SELECT remaining FROM delegations").fetchone(), (17,))
                self.assertEqual(db.execute("SELECT value,abandoned FROM requests").fetchone(), (None, 0))
                db.execute("UPDATE admissions SET outcome=NULL WHERE request=?", (stop["request"],))
                db.commit()
                host.revoke()
                self.assertEqual(read("action", lookup), expected)
                self.assertEqual(db.execute("SELECT count(*) FROM interrupt_pins").fetchone(), (1,))
            self.assertEqual(keys.read_bytes(), b"\x1b")

    def interrupt_race(self, change):
        probe = self.fixture.root / "turn-probe"
        probe.mkdir()
        (probe / "record").touch()
        origin = self.existing("codex")
        with closing(self.install("tally", "codex", TALLY, existing=origin, interrupt=True)) as host:
            target, = host.targets
            self.enqueue_send(host)
            self.pump_until(host, lambda: bool(self.sends))
            (_, send, _), = self.sends
            self.fixture.wait((probe / "working").exists)
            query = dict(self.lookups[send], owner=self.machine, target=target, slot=0, origin=origin)
            stop = self.interrupt_request(query, self.fixture.cli("turn", query)["turn"])
            # Make the competing change visible at the admission commit,
            # after positive native proof and before the terminal writer.
            with closing(sqlite3.connect(self.fixture.root / "state/provider-inbox-v1/results.sqlite3")) as db:
                db.execute("CREATE TRIGGER race AFTER INSERT ON interrupt_pins BEGIN " + change + "; END")
                db.commit()
                self.assertEqual(self.fixture.cli("interrupt", stop), {"status": "refused"})
                self.assertEqual(db.execute("SELECT send FROM interrupt_pins").fetchall(), [(send,)])
            self.assertFalse((probe / "keys").exists())
            self.assertFalse((self.fixture.root / "state/interrupt_receipts" / (stop["request"] + ".json")).exists())

    def test_answer_at_interrupt_admission_prevents_escape(self):
        self.interrupt_race("UPDATE requests SET value=1 WHERE request=new.send")

    def test_revocation_at_interrupt_admission_prevents_escape(self):
        self.interrupt_race("UPDATE scopes SET revoked=1")

    def test_owner_turn_requires_the_current_native_turn_of_the_admitted_send(self):
        probe = self.fixture.root / "turn-probe"
        probe.mkdir()
        origin = self.existing("codex")
        read = self.fixture.cli
        with closing(self.install("tally", "codex", TALLY, existing=origin)) as host:
            target, = host.targets
            self.enqueue_send(host)
            self.pump_until(host, lambda: bool(self.sends))
            (name, request, _), = self.sends
            self.assertEqual(host.audit()[-1]["delivery"], "submitted")
            self.fixture.wait((probe / "working").exists)
            receipt = self.fixture.root / "state/input_receipts" / (request + ".json")
            original = receipt.read_bytes()
            self.assertTrue(json.loads(original)["codex_terminal_turn_id"])
            lookup = self.lookups[request]
            query = dict(lookup, owner=self.machine, target=target, slot=0, origin=origin)
            current = read("turn", query)
            self.assertEqual(current, dict(status="current", request=request, turn=current.get("turn")))
            self.assertRegex(current["turn"], r"^[0-9a-f]{64}\Z")
            # A matching proof on an earlier installation has no authority.
            stop = self.interrupt_request(query, current["turn"])
            self.assertEqual(read("interrupt", stop), {"status": "refused"})
            self.assertEqual(read("turn", query), current)
            for other in (dict(query, request=native.uid()), dict(query, input_sha256="b" * 64)):
                self.assertEqual(read("turn", other), dict(status="unproven", request=other["request"]))
            read("turn", dict(query, key=native.uid()), error="authority")
            read("turn", dict(query, **self.fixture.grant()), error="authority")
            read("turn", dict(query, origin=dict(origin, run_id=native.uid())), error="origin")
            events = {key: value for key, value in query.items() if key not in ("request", "input_sha256")}
            events["after"] = 0
            self.assertIn("events", read("events", events))
            for operation, body, field in (("turn", query, "request"), ("events", events, "after")):
                with self.subTest(operation=operation):
                    read(operation, dict(query, after=0), error="input")
                # Preserve duplicate keys on stdin, including inside the worker pin.
                for key in ("grant", field, "origin", "run_id"):
                    with self.subTest(operation=operation, duplicate=key):
                        value = origin[key] if key == "run_id" else body[key]
                        pair = json.dumps({key: value})[1:-1]
                        raw = json.dumps(body)
                        self.assertEqual(raw.count(pair), 1)
                        duplicate = raw.replace(pair, pair + "," + pair)
                        self.assert_owner_wire_error(operation, duplicate, {"error": "input"})
            self.assertEqual(read("turn", query), current)

            # The worker still holds the original file open while a byte-for-byte
            # copy occupies its path. Only restoring that file recovers the proof.
            sessions = self.fixture.root / ".codex/sessions"
            rollout, = sessions.rglob("rollout-" + origin["conversation_id"] + ".jsonl")
            self.assertEqual(str(rollout), self.fixture.binding(name)["transcript"])
            held = rollout.rename(probe / "held.jsonl")
            try:
                rollout.write_bytes(held.read_bytes())
                self.assertFalse(rollout.samefile(held))
                self.assertEqual(read("turn", query), dict(status="unproven", request=request))
            finally:
                held.replace(rollout)
            self.assertEqual(read("turn", query), current)

            # The queue can change without another hook or terminal redraw.
            with closing(sqlite3.connect(self.fixture.root / ".codex/queue_1.sqlite")) as db:
                db.executescript("PRAGMA journal_mode=WAL;"
                                 "CREATE TABLE queued_items(id TEXT PRIMARY KEY, thread_id TEXT, queue_order INTEGER)")
                db.execute("INSERT INTO queued_items VALUES(?,?,0)", (native.uid(), native.uid()))
                db.commit()
                self.assertEqual(read("turn", query), current)
                db.execute("INSERT INTO queued_items VALUES(?,?,0)", (native.uid(), origin["conversation_id"]))
                db.commit()
                self.assertEqual(read("turn", query), dict(status="unproven", request=request))
                db.execute("DELETE FROM queued_items WHERE thread_id=?", (origin["conversation_id"],))
                db.commit()
                self.assertEqual(read("turn", query), current)

            # A delayed Stop leaves the hook state busy after native completion.
            # A later identical prompt cannot transfer the still-open ticket.
            for stage, following, activity in (("working", "before-stop", "busy"),
                                               ("before-stop", "idle", "idle"),
                                               ("idle", "repeat", "busy")):
                (probe / stage).unlink()
                self.fixture.wait((probe / following).exists)
                record = self.fixture.binding(name)
                self.assertEqual(record["run_id"], origin["run_id"])
                self.assertEqual(record["conversation_id"], origin["conversation_id"])
                self.assertEqual(record["activity"], activity)
                self.assertEqual(read("turn", query), dict(status="unproven", request=request))
            self.assertEqual(read("receipt", lookup), dict(status="waiting", active=True))
            self.assertEqual(receipt.read_bytes(), original)
            self.assertEqual(len(self.sends), 1)
            host.revoke()
            self.assert_owner_wire_error("turn", json.dumps(query), {"status": "closed"})

    def test_owner_refuses_fresh_kimi_or_a_changed_attachment(self):
        origin = self.existing("kimi")
        verify = self.fixture.cli
        verify("first", dict(name=origin["name"], session_id=origin["session_id"]), error="origin")
        slot = dict(target="1"*32, slot=0, agent="kimi", folder=str(self.fixture.project))
        grant = dict(owner=self.machine, package="test.kimi", generation=native.uid(), project=self.project,
                     key=native.uid(), sha256="a"*64, expires=int(time.time()) + 600, limit=2)
        verify("authorize", dict(grant, slots=[slot]), error="slot")
        attached = dict(slot, existing=origin)
        verify("authorize", dict(grant, slots=[dict(attached, account="native-kimi", model="fixture",
                                                      effort="high")]), error="slot")
        for change in (dict(account="other"), dict(model="other"), dict(folder=str(self.fixture.root)),
                       dict(agent="codex"), dict(existing=dict(origin, launch_id=native.uid())),
                       dict(existing=dict(origin, conversation_id=origin["conversation_id"].removeprefix("session_")))):
            verify("authorize", dict(grant, slots=[dict(attached, **change)]), error="origin")
        self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)
        self.assertFalse(self.sends)

    def test_existing_kimi_settles_two_independent_providers_after_lost_send_replies(self):
        origin = self.existing("kimi")
        self.assertTrue(origin["conversation_id"].startswith("session_"))
        argv = self.fixture.root / "argv.jsonl"
        before = argv.read_bytes()
        for n, (package, source, expected) in enumerate((
                ("tally", TALLY, {"sum": 42}),
                ("catalog", self.catalog_with_reasons(), {"plum": "fruit", "reason": "One stone inside the ripe fruit."})), 1):
            with self.subTest(package=package):
                with closing(self.install(package, "kimi", source, existing=origin)) as host:
                    request = self.enqueue_send(host)
                    self.lose_send_reply(host)
                with closing(self.Host(self.fixture.root / package, cli=test_pause.HGS)) as host:
                    self.check_recovery(host, request, expected)
                self.wait_for_result("kimi", n)
                self.assertEqual(len(self.sends), n)
                self.assertEqual(self.sends[-1][0], origin["name"])
                self.assertEqual(argv.read_bytes(), before)
                binding = self.fixture.binding(origin["name"])
                self.assertEqual(binding["input_native_hook_context"]["turn_id"], n)
                self.assertEqual(binding["input_native_hook_context"]["request_id"], self.sends[-1][1])
        self.assertFalse(self.first_queries)

    def check_reattachment(self, origin):
        agent = origin["name"].split("/")[0]
        with closing(self.install("successor", agent, TALLY, existing=origin)) as successor:
            self.assertEqual(successor.step(), dict(phase="start", status="unknown"))
            successor.pump()
            row, = successor.audit()
            self.assertEqual((row["state"], row["name"]), ("confirmed", origin["name"]))
            self.assertNotEqual(row["request"], origin["launch_id"])
            lookup = dict(successor._owner(self.machine), request=row["request"], input_sha256=row["digest"])
            self.assertEqual(self.fixture.cli("action", lookup),
                             dict(status="attached", owner=self.machine, request=row["request"], origin=origin))
            successor.revoke()
        self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)

    def test_existing_draft_after_registration_settles_without_offering_input(self):
        self.check_existing_draft("claude")

    def test_existing_kimi_draft_prevents_input_after_registration(self):
        self.check_existing_draft("kimi")

    def check_existing_draft(self, agent):
        origin = self.existing(agent)
        pane = "=" + origin["name"] + ":"
        with closing(self.install("catalog", agent, CATALOG, existing=origin)) as host:
            self.enqueue_send(host)
            run = host._run

            def type_before_delivery(argv, stdin):
                if "send" in argv:
                    lookup = self.lookups[json.loads(stdin)["request"]]
                    self.assertEqual(self.fixture.cli("receipt", lookup), dict(active=True, status="waiting"))
                    self.fixture.t("send-keys", "-t", pane, "-l", "d")
                    self.fixture.wait(lambda: "existing draft" in self.fixture.t("capture-pane", "-p", "-t", pane))
                return run(argv, stdin)

            with patch.object(host, "_run", type_before_delivery):
                host.pump()
            (_, request, _), = self.sends
            lookup = self.lookups[request]
            refused = dict(status="not_offered", proof="native_input_lock")
            self.assertEqual(self.fixture.cli("action", lookup), refused)
            self.pump_until(host, lambda: host.audit()[-1]["state"] == "refused")
            self.assertEqual(host.audit()[-1]["delivery"], "not_offered")
            self.assertEqual(self.fixture.cli("receipt", lookup)["status"], "abandoned")
            host.revoke()
            self.assertEqual(self.fixture.cli("action", lookup), refused)
        self.check_reattachment(origin)
        self.assertIn("existing draft", self.fixture.t("capture-pane", "-p", "-t", pane))
        self.assertFalse((self.fixture.root / ("answers-" + agent)).exists())
        self.assertEqual(len(self.sends), 1)

    def private_inbox(self):
        path = self.fixture.root / "state/provider-inbox-v1/results.sqlite3"
        return closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True))

    def interrupt_settlement(self, host, origin):
        self.enqueue_send(host)
        self.lose_send_reply(host)
        self.wait_for_result("codex")
        (name, request, digest), = self.sends
        lookup = self.lookups[request]
        expected = dict(status="submitted", transport="terminal", name=name, request_id=request,
                        run_id=origin["run_id"], conversation_id=origin["conversation_id"], digest=digest)
        # Model a crash after the terminal committed its original delivery but
        # before the owner journal recorded that outcome. Never edit the native
        # receipt, which must be the sole evidence for recovery.
        with self.private_inbox() as db, db:
            row, = db.execute("""SELECT a.outcome,p.digest FROM admissions a JOIN delivery_pins p USING(request)
                                WHERE a.grant_id=? AND a.request=? AND a.input=? AND a.operation='send'""",
                              (lookup["grant"], request, lookup["input_sha256"]))
            self.assertEqual((json.loads(row[0]), row[1]), (expected, digest))
            changed = db.execute("UPDATE admissions SET outcome=NULL WHERE grant_id=? AND request=?",
                                 (lookup["grant"], request))
            self.assertEqual(changed.rowcount, 1)
        approval = json.loads(host.db.execute("SELECT approval FROM owners").fetchone()[0])
        other = dict(approval, key=native.uid(), project=native.uid(), generation=native.uid())
        self.fixture.cli("authorize", other, error="occupied")
        return lookup, expected, other

    def test_original_submission_settles_after_revoke_and_allows_reattachment(self):
        origin = self.existing("codex")
        with closing(self.install("tally", "codex", TALLY, existing=origin)) as host:
            lookup, expected, _ = self.interrupt_settlement(host, origin)
            host.remove()
            self.assertIsNone(host.db.execute("SELECT approval FROM owners").fetchone()[0])
        # No action lookup or operator key is needed to settle a prior send.
        with self.private_inbox() as db:
            row, = db.execute("SELECT outcome FROM admissions WHERE request=?", (lookup["request"],))
            self.assertEqual(json.loads(row[0]), expected)
        self.check_reattachment(origin)
        self.assertEqual(self.fixture.cli("action", lookup), expected)
        self.wait_for_result("codex")
        self.assertEqual(len(self.sends), 1)

    def test_closed_owner_recovers_late_proof_before_a_fresh_claim(self):
        origin = self.existing("codex")
        with closing(self.install("tally", "codex", TALLY, existing=origin)) as host:
            lookup, expected, other = self.interrupt_settlement(host, origin)
            with self.private_inbox() as db, db:
                # Withhold the original pin while the coordinator retires.
                db.execute("DELETE FROM delivery_pins WHERE request=?", (lookup["request"],))
            host.remove()
        self.fixture.cli("authorize", other, error="occupied")
        with self.private_inbox() as db, db:
            db.execute("INSERT INTO delivery_pins VALUES(?,?)", (lookup["request"], expected["digest"]))
        self.check_reattachment(origin)
        with self.private_inbox() as db:
            row, = db.execute("SELECT outcome FROM admissions WHERE request=?", (lookup["request"],))
            self.assertEqual(json.loads(row[0]), expected)
        self.assertEqual(len(self.sends), 1)

    def test_unknown_submission_with_wrong_or_missing_delivery_pin_keeps_claim(self):
        origin = self.existing("codex")
        with closing(self.install("tally", "codex", TALLY, existing=origin)) as host:
            lookup, expected, other = self.interrupt_settlement(host, origin)
            with self.private_inbox() as db, db:
                db.execute("UPDATE delivery_pins SET digest=? WHERE request=?", ("0" * 64, lookup["request"]))
            host.revoke()
        self.assertNotEqual(expected["digest"], "0" * 64)
        for damage in ("wrong", "missing"):
            with self.subTest(damage=damage):
                with self.private_inbox() as db, db:
                    if damage == "wrong":
                        changed = db.execute("UPDATE delivery_pins SET digest=? WHERE request=?",
                                             ("0" * 64, lookup["request"]))
                    else:
                        changed = db.execute("DELETE FROM delivery_pins WHERE request=?", (lookup["request"],))
                    self.assertEqual(changed.rowcount, 1)
                self.assertEqual(self.fixture.cli("action", lookup), {"status": "unknown"})
                self.fixture.cli("authorize", other, error="occupied")
        self.wait_for_result("codex")
        self.assertEqual(len(self.sends), 1)
        self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)

    def test_existing_workers_recover_lost_attachments_and_receive_only_one_message(self):
        for package, agent, source, result in (("tally", "codex", TALLY, {"sum": 42}),
                                              ("catalog", "claude", CATALOG, {"plum": "fruit"})):
            with self.subTest(agent=agent):
                origin = self.existing(agent)
                argv = self.fixture.root / "argv.jsonl"
                before = argv.read_bytes()
                actions = []
                with closing(self.install(package, agent, source, existing=origin)) as host:
                    self.assertEqual(host.step(), dict(phase="start", status="unknown"))
                    run = host._run

                    def lose(args, stdin):
                        out = run(args, stdin)
                        self.assertEqual(args[1:], ["extension", "provider", "start", "--json"])
                        actions.append((json.loads(stdin), json.loads(out)))
                        raise TimeoutError("attachment response lost")

                    with patch.object(host, "_run", lose):
                        host.pump()
                    self.assertEqual(host.audit()[0]["state"], "unknown")
                (action, receipt), = actions
                self.assertNotEqual(action["request"], origin["launch_id"])
                self.assertEqual(receipt, dict(status="attached", owner=self.machine,
                                               request=action["request"], origin=origin))
                self.assertEqual(self.fixture.cli("start", action), receipt)
                self.assert_owner_refusal("start", dict(action, request=native.uid()))
                with closing(self.Host(self.fixture.root / package, cli=test_pause.HGS)) as host:
                    with patch.object(host, "_run", wraps=host._run) as calls:
                        host.pump()
                        calls.assert_called_once()
                        self.assertEqual(calls.call_args.args[0][1:], ["extension", "provider", "action", "--json"])
                    self.assertEqual(host.step(), dict(phase="start", status="confirmed"))
                    self.assertEqual(host.step(), dict(phase="send", status="unknown"))
                    self.check_recovery(host, self.calls[-1], result)
                self.wait_for_result(agent)
                self.assertEqual(self.sends[-1][0], origin["name"])
                self.assertEqual(argv.read_bytes(), before)
                self.assertEqual(self.fixture.binding(origin["name"])["run_id"], origin["run_id"])
        self.assertEqual(len(self.sends), 2)
        self.assertFalse(self.first_queries)

    def test_only_one_approval_can_claim_an_existing_launch(self):
        origin = self.existing("codex")
        with closing(self.install("tally", "codex", TALLY, existing=origin)) as host:
            approval = json.loads(host.db.execute("SELECT approval FROM owners").fetchone()[0])
            previous = host._owner(self.machine)
            self.assertEqual(self.fixture.cli("authorize", approval)["grant"], previous["grant"])
            other = dict(approval, key=native.uid(), project=native.uid(), generation=native.uid())
            slot, = other["slots"]
            for change in (dict(fingerprint="a"*64), dict(run_id=native.uid()),
                           dict(conversation_id=""), dict(machine_id=native.uid())):
                forged = dict(slot, existing=dict(origin, **change))
                self.fixture.cli("authorize", dict(other, slots=[forged]), error="origin")
            self.fixture.cli("authorize", dict(other, slots=[dict(slot, existing=None)]), error="input")
            self.fixture.cli("authorize", other, error="occupied")
            host.revoke()
            renewed = self.fixture.cli("authorize", other)
            # A delayed rotation of the first approval cannot reacquire the worker.
            self.fixture.cli("authorize", dict(approval, previous=previous, generation=native.uid(),
                                               key=native.uid()), error="authority")
            control = {k: renewed[k] for k in ("grant", "key")}
            self.assertEqual(self.fixture.cli("revoke", control), {"status": "revoked"})
        self.assertFalse(self.sends)
        self.assertEqual(len((self.fixture.root / "argv.jsonl").read_text().splitlines()), 1)

    def test_an_existing_slot_never_launches_or_follows_a_resumed_session(self):
        origin = self.existing("claude")
        with closing(self.install("catalog", "claude", CATALOG, existing=origin)) as host:
            self.assertEqual(host.step(), dict(phase="start", status="unknown"))
            owner, = host.db.execute("SELECT approval, grant_id FROM owners")
            approval = json.loads(owner["approval"])
            check = dict(check=True, request=native.uid(), grant=owner["grant_id"],
                         approval=approval, expires=approval["expires"] + 60)
            self.assertEqual(self.fixture.cli("renew", check),
                             dict(status="eligible", request=check["request"],
                                  grant=check["grant"], expires=check["expires"]))
            self.fixture.hgs("pause", origin["name"])
            self.fixture.resume(origin["name"])
            self.assertNotEqual(self.fixture.binding(origin["name"])["run_id"], origin["run_id"])
            self.fixture.cli("renew", check, error="origin")
            self.assertEqual(host._status(), "active")
            self.assertEqual(host.expires, approval["expires"])
            argv = self.fixture.root / "argv.jsonl"
            before = argv.read_bytes()
            host.pump()
            self.assertEqual(host.step(), dict(phase="start", status="refused"))
            self.assertEqual(host.audit()[0]["state"], "refused")
            host.pump()
            self.assertEqual(argv.read_bytes(), before)
            self.assertFalse(self.sends)

    def test_lost_renewal_reply_after_worker_replacement_cannot_extend_again(self):
        origin = self.existing("claude")
        with closing(self.install("catalog", "claude", CATALOG, existing=origin)) as host:
            owner, = host.db.execute("SELECT approval, grant_id FROM owners")
            approval = json.loads(owner["approval"])
            request = dict(request=native.uid(), grant=owner["grant_id"],
                           approval=approval, expires=approval["expires"] + 60)
            receipt = self.fixture.cli("renew", request)
            self.assertEqual(receipt["status"], "renewed")
            self.fixture.hgs("pause", origin["name"])
            self.fixture.resume(origin["name"])
            self.assertNotEqual(self.fixture.binding(origin["name"])["run_id"], origin["run_id"])
            self.assertEqual(self.fixture.cli("renew", request), receipt)
            later = dict(request, request=native.uid(), approval=dict(approval, expires=request["expires"]),
                         expires=request["expires"] + 60)
            self.fixture.cli("renew", later, error="origin")
            self.fixture.cli("renew", dict(request, expires=later["expires"]), error="conflict")
            self.assertFalse(self.sends)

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

    def test_pending_settings_cannot_be_applied_by_the_first_codex_job(self):
        (self.fixture.root / "deferred-start").touch()
        with closing(self.install("tally", "codex", TALLY)) as host:
            job = self.enqueue_send(host)
            name = host.audit()[0]["name"]
            state = self.fixture.root / "state"
            candidates = [*state.glob("*.json"), *(state / "sessions").glob("*.json"),
                          *(state / "bindings").glob("*.json")]
            record, = (p for p in candidates if json.loads(p.read_bytes()).get("name") == name)
            snapshot = json.loads(record.read_bytes())
            settings = dict(run_id=snapshot["run_id"], conversation_id="", model="fixture")
            record.write_text(json.dumps(dict(snapshot, pending_settings=settings)))
            host.pump()
            host.pump()
            entry = host.audit()[-1]
            self.assertEqual((entry["state"], entry["delivery"]), ("refused", "not_offered"))
            self.assertEqual(self.fixture.binding(name)["pending_settings"], settings)
            self.assertFalse((self.fixture.root / "answers-codex").exists())
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            port = host.connect(host.generation)
            self.assertEqual(port(dict(job, id="c")), dict(status="refused", reason="session"))
            self.assertEqual(host.audit()[0]["problem"], "first_not_offered")
            self.assertEqual(len(host.audit()), 2)

    def test_codex_first_job_binds_the_conversation_for_the_next_send(self):
        (self.fixture.root / "deferred-start").touch()
        with closing(self.install("tally", "codex", TALLY)) as host:
            job = self.enqueue_send(host)
            name = host.audit()[0]["name"]
            original = self.fixture.binding(name)
            self.assertFalse(original.get("conversation_id"))
            self.assertFalse(self.sends)
            self.pump_until(host, lambda: host.step() == {"sum": 42})
            self.wait_for_result("codex")
            (worker, request, digest), = self.sends
            self.assertEqual(worker, name)
            self.assertEqual(self.first_queries, [dict(name=name, session_id=original["session_id"])] * 2)
            bound = json.loads(self.fixture.hgs("extension", "provider", "origin", name, "--json"))
            self.assertTrue(bound["conversation_id"])
            for key in ("launch_id", "session_id", "run_id"):
                self.assertEqual(bound[key], original[key])
            self.assertEqual(self.fixture.cli("receipt", self.lookups[request]),
                             dict(status="confirmed", active=True, value=42, origin=bound))
            receipts = self.fixture.root / "state/input_receipts"
            first = receipts / (request + ".json")
            saved = first.read_bytes()
            proof = json.loads(saved)
            self.assertIs(proof["first_message"], True)
            self.assertEqual(proof["conversation_id"], "")
            self.assertEqual(proof["digest"], digest)
            self.assertEqual(proof["submitted_text"].splitlines()[0], job["text"])

        # Reopen the operator so the second job must use the persisted binding.
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            port = host.connect(host.generation)
            follow = dict(job, id="c", text="Classify plum as fruit (1) or vegetable (2)")
            self.assertEqual(port(follow), {"status": "unknown"})
            query = dict(op="receipt", request=follow)
            self.pump_until(host, lambda: port(query) == dict(status="confirmed", result=1))
            self.wait_for_result("codex", count=2)
            self.assertEqual([entry["state"] for entry in host.audit()], ["confirmed"] * 3)
            self.assertEqual(len(self.sends), 2)
            worker, second, digest = self.sends[1]
            self.assertEqual(worker, name)
            self.assertNotEqual(second, request)
            proof = json.loads((receipts / (second + ".json")).read_bytes())
            self.assertIs(proof["first_message"], False)
            self.assertEqual(proof["run_id"], bound["run_id"])
            self.assertEqual(proof["conversation_id"], bound["conversation_id"])
            self.assertEqual(proof["digest"], digest)
            self.assertEqual(self.fixture.cli("receipt", self.lookups[second]),
                             dict(status="confirmed", active=True, value=1))
            self.assertEqual(first.read_bytes(), saved)

    def test_lost_first_send_reply_recovers_after_codex_session_start(self):
        (self.fixture.root / "deferred-start").touch()
        with closing(self.install("tally", "codex", TALLY)) as host:
            job = self.enqueue_send(host)
            self.lose_send_reply(host)
        self.wait_for_result("codex")
        with closing(self.Host(self.fixture.root / "tally", cli=test_pause.HGS)) as host:
            self.check_recovery(host, job, {"sum": 42})
        self.assertEqual(len(self.sends), 1)

    def test_isolated_programs_recover_their_own_result_after_restart(self):
        with closing(self.install("tally", "codex", TALLY)) as tally, \
                closing(self.install("catalog", "claude", CATALOG)) as catalog:
            add = self.enqueue_send(tally)
            label = self.enqueue_send(catalog)
            self.check_model_launch(tally.audit()[0]["name"], "codex", None)
            self.check_model_launch(catalog.audit()[0]["name"], "claude", None)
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
