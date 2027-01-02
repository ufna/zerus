"""Opt-in Codex model-server contracts in temporary homes on private tmux.

Run HGS_TEST_BIN=/path/to/hgs HGS_CODEX_TEST_BIN=/path/to/codex \
    python3 -B tests/test_provider_model_native.py -v

The provider must stop for review. A second opt-in, ZERUS_TEST_DISPOSABLE_HOOKS=1,
models the owner's answer in the isolated test profile and checks one job.
Independent native terminals exercise the model footer and a keyless loopback
Responses fixture. No test changes the user's trust configuration.
"""
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import uuid

from codex_status import sol_footer
import model_api_fixture

if sys.platform in ("linux", "darwin"):
    import test_pause


MODEL = "lab/coder:7b"


class DirectModelFixture:
    def setUp(self):
        codex = Path(os.environ["HGS_CODEX_TEST_BIN"]).resolve(strict=True)
        path = os.pathsep.join([str(Path(sys.executable).parent), "/usr/bin", "/bin"])
        fx = self.fx = test_pause.Harness()
        # Keep socket paths short and never pass through an outer agent profile.
        with patch.dict(os.environ, {"PATH": path}, clear=True), \
                patch.object(tempfile, "tempdir", str(Path("/tmp").resolve())):
            fx.setUp()
        self.addCleanup(fx.tearDown)
        (fx.bin / "codex").unlink()
        (fx.bin / "codex").symlink_to(codex)
        self.home = fx.root / ".codex"
        self.home.mkdir(mode=0o700)
        fx.env.update(CODEX_HOME=str(self.home), HGS_MODEL_SERVERS_PREVIEW="1",
                      TMUX_TMPDIR=str(fx.root), TERM="xterm-256color")
        for key in ("TMPDIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            directory = fx.root / key.lower()
            directory.mkdir(mode=0o700)
            fx.env[key] = str(directory)
        server = model_api_fixture.Server(fx.root, str(fx.project))
        self.addCleanup(server.server_close)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(server.shutdown)
        self.url = f"http://127.0.0.1:{server.server_port}"

    def profile(self, provider=""):
        (self.home / "config.toml").write_text(
            "check_for_update_on_startup=false\n" + provider + "[features]\nplugins=false\nhooks=true\n")
        result = subprocess.run([self.fx.bin / "codex", "features", "list"], env=self.fx.env, cwd=self.fx.project,
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20, check=True)
        plugins = [row[-1] for row in map(str.split, result.stdout.splitlines()) if row[:1] == ["plugins"]]
        self.assertEqual(plugins, ["false"], "The private Codex home must disable plugin synchronization")

    def wait(self, label, check):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if value := check():
                return value
            time.sleep(.1)
        self.fail(label)

    def inspect(self, name):
        return json.loads(self.fx.hgs("inspect", name, "--skip-processes", "--after", str(2**63-1),
                                     cwd=self.fx.project))

    def accept_fixture_hooks(self, info, binding):
        # A separate owner action, like test_codex_input_native. The provider
        # has no question or trust operation. Use only this fixture's run.
        fx = self.fx
        self.assertEqual(Path(fx.env["HOME"]).resolve(), fx.root.resolve())
        self.assertEqual(Path(binding["agent_home"]).resolve(), fx.root.resolve() / ".codex")
        self.assertEqual(Path(binding["launch_dir"]).resolve(), fx.project.resolve())
        self.assertTrue(binding["model_server"]["root"].startswith("http://127.0.0.1:"))
        card, = [q for q in info["pending_questions"] if q["source"] == "codex_hooks_trust"]
        answer = dict(request_id=str(uuid.uuid4()), expected_run_id=binding["run_id"],
                      expected_conversation_id=binding.get("conversation_id") or "",
                      question_id=card["question_id"], expected_question_hash=card["question_hash"],
                      answers=[dict(question_id="hooks_trust", selected_option_ids=["trust"], text="")])
        response = fx.custody.run([str(test_pause.HGS), "answer", binding["name"], "--json"],
                                  input=json.dumps(answer).encode(), cwd=fx.project, env=fx.env,
                                  capture_output=True, timeout=20, check=True)
        self.assertEqual(json.loads(response.stdout)["status"], "answered")


@unittest.skipUnless(sys.platform in ("linux", "darwin") and test_pause.TMUX
                     and os.environ.get("HGS_CODEX_TEST_BIN") and os.environ.get("HGS_TEST_BIN"),
                     "requires isolated native Codex, hgs and tmux")
class NativeProviderModel(DirectModelFixture, unittest.TestCase):
    def test_provider_launch_leaves_hook_review_manual(self):
        self.trial(approve=False)

    @unittest.skipUnless(os.environ.get("ZERUS_TEST_DISPOSABLE_HOOKS") == "1",
                         "requires explicit fixture hook review in a disposable profile")
    def test_owner_review_then_one_provider_job_on_a_direct_model(self):
        self.trial(approve=True)

    @unittest.skipUnless(os.environ.get("ZERUS_TEST_DISPOSABLE_HOOKS") == "1",
                         "requires a separate owner in a disposable profile")
    def test_owner_turn_tracks_only_the_pending_provider_job(self):
        self.trial(True, established=True)

    @unittest.skipUnless(os.environ.get("ZERUS_TEST_DISPOSABLE_HOOKS") == "1",
                         "requires a separate owner in a disposable profile")
    def test_interrupt_only_the_providers_own_active_turn_and_recover_lost_reply(self):
        self.trial(True, established=True, interrupt=True)

    def trial(self, approve, *, established=False, interrupt=False):
        with patch.object(sys, "path", [str(test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab.session_host import Host

        self.profile()
        fx = self.fx
        config = fx.root / "cfg/model-servers.json"
        config.touch(mode=0o600)
        server = dict(name="fixture", kind="openai", base_url=self.url + "/v1")
        config.write_text(json.dumps(dict(version=1, servers=[server])))
        machine = json.loads(fx.hgs("graph", "snapshot", "--json", cwd=fx.project))["machine_id"]
        program = fx.root / "trial.py"
        program.write_text("# Native operator contract\n")
        slot = dict(agent="codex", folder=str(fx.project), model=MODEL, server=dict(name="fixture", root=self.url))
        if interrupt:
            program.write_text('# zerus-provider: {"id":"test.direct","name":"Direct","api":"provider.session/1",'
                               '"targets":"1","interrupt":"1"}\n')
            slot["interrupt"] = True
        review = dict(package="test.direct", project=str(uuid.uuid4()), sha256=sha256(program.read_bytes()).hexdigest(),
                      expires=int(time.time()) + 600, limit=3 if interrupt else 2,
                      targets=[dict(machine=machine, slots=[slot])])

        def run(host, argv, stdin):
            self.assertEqual(argv[0], str(test_pause.HGS))
            return fx.custody.run(argv, env=fx.env, cwd=fx.project, input=stdin or b"", capture_output=True,
                                  timeout=host.cli_timeout, check=True).stdout

        with patch.object(Host, "_run", run), closing(Host.install(fx.root / "operator", program, review,
                                                                  cli=test_pause.HGS)) as host:
            try:
                port = host.connect(host.generation)
                target, = port(dict(op="targets"))["targets"]
                start = dict(op="start", id="worker", target=target)
                self.assertEqual(port(start), dict(status="unknown"))
                host.pump()
                launch, = host.audit()
                self.assertEqual(launch["state"], "launched", launch["problem"])
                name = launch["name"]

                def review_pending():
                    info = self.inspect(name)
                    return any(q.get("source") == "codex_hooks_trust" for q in info.get("pending_questions", []))

                self.wait("Expected the fresh Codex hook review", review_pending)
                # The review can appear between a readiness sample and the
                # later panel read in one inspect. Check the settled review.
                info = self.inspect(name)
                self.assertIn("codex_hooks_trust", [q.get("source") for q in info["pending_questions"]])
                self.assertFalse(info["first_message_can_send"])
                self.assertFalse(info.get("model"))
                binding = fx.binding(name)
                self.assertEqual(binding["agent_home"], str(self.home))
                self.assertEqual(binding["launch_id"], launch["request"])
                self.assertEqual(binding["model_server"], dict(server="fixture", root=self.url, model=MODEL))
                host.pump()
                self.assertEqual(port(dict(op="receipt", request=start)), dict(status="unknown"))
                self.assertEqual(host.audit(), [launch])
                self.assertEqual(model_api_fixture.requests(fx.root), [])
                if approve:
                    self.first_job(host, port, start, info, binding, established, interrupt)
            finally:
                host.revoke()

    def first_job(self, host, port, start, info, binding, established, interrupt):
        self.accept_fixture_hooks(info, binding)
        fx = self.fx
        if established:
            # Give this private session a real conversation before the
            # operator acquires it. This turn belongs to the test owner.
            self.wait("Expected an empty composer",
                      lambda: self.inspect(binding["name"]).get("first_message_can_send"))
            bootstrap = "Start the test conversation."
            fx.t("send-keys", "-t", binding["pane"], "-l", bootstrap)
            self.wait("Expected the initial draft", lambda: bootstrap in
                      fx.t("capture-pane", "-p", "-t", binding["pane"]))
            time.sleep(.35)  # Keep Enter out of Codex's native paste burst.
            fx.t("send-keys", "-t", binding["pane"], "Enter")
            self.wait("Expected the initial reply", lambda: model_api_fixture.REPLY in
                      fx.t("capture-pane", "-p", "-t", binding["pane"]))
            self.wait("Expected an idle conversation", lambda:
                      fx.binding(binding["name"]).get("activity") == "idle")

        def receipt(request):
            host.pump()
            status = port(dict(op="receipt", request=request))
            if status["status"] != "unknown":
                self.assertEqual(status["status"], "confirmed")
                return status

        launched = self.wait("Expected the approved model", lambda: receipt(start))
        prompt = "Respond with the fixture marker."
        job = dict(op="send", id="job", session=launched["session"], text=prompt)
        self.assertEqual(port(job), dict(status="unknown"))
        if established:
            self.observe_turn(host, job, prompt, receipt, port if interrupt else None)
        else:
            self.wait("Expected provider delivery", lambda: receipt(job))
            self.wait("Expected the fixture response", lambda: model_api_fixture.REPLY in
                      fx.t("capture-pane", "-p", "-t", binding["pane"]))
        host.pump()
        # A separate thread title request can quote the instruction. Count
        # only the original full body, including its private result ticket.
        wire, = host.db.execute("SELECT wire FROM effects WHERE id='job'").fetchone()
        original = json.loads(wire)["text"]
        self.assertTrue(original.startswith(prompt + "\n\nZerus result ticket "))
        posts = [r for r in model_api_fixture.requests(fx.root)
                 if r["method"] == "POST" and r["prompt"] == original]
        self.assertEqual([(r["route"], r["model"]) for r in posts], [("/v1/responses", MODEL)])
        self.assertEqual(len(host.audit()), 3 if interrupt else 2)

    def observe_turn(self, host, job, prompt, receipt, interrupt_port):
        # Delay only the loopback model reply. The terminal, rollout,
        # prompt hook and both permission checks run normally.
        arrived, release = threading.Event(), threading.Event()
        original = model_api_fixture.plan

        def delayed(body, project):
            if (model_api_fixture.typed(body) or "").startswith(prompt + "\n\nZerus result ticket "):
                arrived.set()
                release.wait(50)
            return original(body, project)

        with patch.object(model_api_fixture, "plan", delayed):
            try:
                self.wait("Expected provider delivery", lambda: receipt(job))
                self.assertTrue(arrived.wait(10))
                start, send = host.audit()
                args = (send["id"], send["request"], send["digest"], send["generation"])

                def current():
                    return host.current_turn(*args)

                proof = self.wait("Expected the submitted native turn", current)
                self.assertRegex(proof, r"^[0-9a-f]{64}$")
                self.assertEqual(current(), proof)
                if interrupt_port:
                    self.interrupt_job(host, interrupt_port, job, start, send, current)
                    return
            finally:
                release.set()
        self.wait("Expected the native turn to finish",
                  lambda: self.fx.binding(start["name"]).get("activity") == "idle")
        self.assertIsNone(current())
        self.assertEqual(host.audit(), [start, send])

    def interrupt_job(self, host, port, job, start, send, current):
        fx = self.fx
        before = fx.binding(start["name"])
        transcript = Path(before["transcript"])
        original = host._provider
        answers = []

        def lose_reply(machine, op, data):
            answer = original(machine, op, data)
            if op == "interrupt":
                answers.append(answer)
                raise TimeoutError("lost owner acknowledgement")
            return answer

        stop = dict(op="interrupt", id="pause", session=job["session"], expected=job["id"])
        self.assertEqual(port(stop), dict(status="unknown"))
        with patch.object(host, "_provider", lose_reply):
            host.pump()
            self.assertEqual([a["status"] for a in answers], ["submitted"])
            self.assertEqual(port(dict(op="receipt", request=stop)), dict(status="unknown"))
            host.pump()
            self.assertEqual(port(dict(op="receipt", request=stop)), dict(status="confirmed"))
            self.assertEqual(port(stop), dict(status="confirmed"))
            self.assertEqual(port(dict(stop, id="again"))["status"], "refused")
            host.pump()
        self.assertEqual(len(answers), 1)
        # A receipt proves submission. Independently check Codex itself
        # recorded an interrupted turn while the model reply is held back.
        self.wait("Expected Codex to record the interruption",
                  lambda: b'"turn_aborted"' in transcript.read_bytes())
        self.assertIsNone(current())
        after = fx.binding(start["name"])
        for key in ("run_id", "session_id", "conversation_id", "pane"):
            self.assertEqual(after[key], before[key])
        self.assertEqual(host.audit()[:2], [start, send])
        self.assertEqual(port(dict(op="receipt", request=job)), dict(status="confirmed"))

    def direct(self, *prompt, model=MODEL):
        # A separate untracked terminal with no configured hooks or grants.
        self.profile('model_provider="hgs-fixture"\n[model_providers.hgs-fixture]\n'
                     f'name="fixture"\nwire_api="responses"\nbase_url="{self.url}/v1"\n')
        name = "codex/p/direct"
        self.fx.t("new-session", "-d", "-s", name, "-x", "110", "-y", "35", "-c", str(self.fx.project),
                  str(self.fx.bin / "codex"), "--no-daemon", "--model", model, *prompt)
        pane = self.fx.t("display-message", "-p", "-t", "=" + name + ":", "#{pane_id}").strip()
        return name, pane

    def test_observe_model_on_the_empty_native_composer(self):
        name, pane = self.direct()
        self.wait("Expected the native model footer", lambda: MODEL + " default · " in
                  self.fx.t("capture-pane", "-p", "-t", pane))
        self.check_observation(name, pane, MODEL)

    def test_native_sol_footer_preserves_the_direct_model_id(self):
        model = "gpt-6.1-sol"
        name, pane = self.direct(model=model)
        footer = self.wait("Expected a native Sol footer", lambda: sol_footer(
            self.fx.t("capture-pane", "-p", "-t", pane)))
        self.check_observation(name, pane, model, footer["label"])

    def check_observation(self, name, pane, model, label=None):
        fx = self.fx
        # As in test_input.InputTransport, seed private metadata for inspect
        # only. There is no supervisor, model observation or send authority.
        pid = int(fx.t("display-message", "-p", "-t", pane, "#{pane_pid}"))
        start = subprocess.check_output(["ps", "-p", str(pid), "-o", "lstart="], text=True,
                                        env=dict(fx.env, LC_ALL="C", TZ="UTC"), timeout=5).strip()
        run = str(uuid.uuid4())
        fx.t("set-option", "-t", "=" + name + ":", "@hgs_run", run)
        record = dict(version=1, name=name, agent="codex", run_id=run, conversation_id="", pid=pid,
                      process_start=start, pane=pane, activity="unknown", phase="unknown", created=time.time(),
                      cwd=str(fx.project), launch_dir=str(fx.project), agent_home=str(self.home),
                      model_server=dict(server="fixture", root=self.url, model=model))
        state = fx.root / "state"
        state.mkdir(mode=0o700, exist_ok=True)
        (state / (sha256(name.encode()).hexdigest() + ".json")).write_text(json.dumps(record))
        info = self.inspect(name)
        self.assertEqual(info["model"], model, label)
        self.assertFalse(info["first_message_can_send"])
        self.assertEqual(model_api_fixture.requests(fx.root), [])

    def test_native_model_sends_one_ordinary_prompt_to_loopback(self):
        prompt = "Respond with the fixture marker."
        _, pane = self.direct(prompt)
        self.wait("Expected the local Responses reply", lambda: model_api_fixture.REPLY in
                  self.fx.t("capture-pane", "-p", "-t", pane))
        # Codex can make a separate title request on the same connection.
        replies = [r for r in model_api_fixture.requests(self.fx.root) if r["method"] == "POST"]
        self.assertEqual([r["prompt"] for r in replies if r["prompt"] == prompt], [prompt])
        self.assertTrue(all(r["route"] == "/v1/responses" and r["model"] == MODEL for r in replies))


if __name__ == "__main__":
    unittest.main()
