"""Provider results from genuine hgs launch trees with scripted Codex, Claude and Kimi.

Run HGS_TEST_BIN=/absolute/path/to/hgs python3 -B tests/test_provider_result_native.py.
The agents run on a private tmux socket. No accounts or model calls are needed.
Only the result route is native. The SDK consumers use the example lab for
start and send. Use ZERUS_TEST_BWRAP=1 for Linux provider isolation.
"""
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import test_fork
import test_pause


# The controller can deliver a test vector but cannot supply the tool's
# environment. Execute the real CLI below the launcher's original agent.
PROBE = r'''
    if line.strip() == "provider-result":
        folder = home / os.environ["HGS_RUN_ID"]
        request = json.loads((folder / "request").read_text())
        argv = ["self"] if request is None else ["extension", "provider", "result"]
        if (home / "hold").exists():
            (folder / "ready").touch()
            deadline = time.monotonic() + 15
            while (home / "hold").exists():
                if time.monotonic() >= deadline:
                    raise TimeoutError("fixture barrier never released")
                time.sleep(0.01)
        result = subprocess.run([__CLI__, *argv, "--json"], text=True,
                                input=json.dumps(request), capture_output=True, timeout=10)
        tmp = folder / "pending"
        tmp.write_text(json.dumps([result.returncode, result.stdout, result.stderr]))
        tmp.replace(folder / "response")
        continue
'''


def uid():
    return str(uuid.uuid4())


@unittest.skipUnless(test_pause.TMUX and sys.platform in ("linux", "darwin"),
                     "requires Linux or macOS with tmux")
class ProviderResults(test_fork.Base):
    def setUp(self):
        # Retain only the interpreter and system tools. In particular no
        # account paths, user bus or outer tmux environment reach this test.
        path = os.pathsep.join([str(Path(sys.executable).parent), "/usr/bin", "/bin"])
        scratch = str(Path("/tmp").resolve())
        with patch.dict(os.environ, {"PATH": path}, clear=True), patch.object(tempfile, "tempdir", scratch):
            super().setUp()
        self.env.update(XDG_RUNTIME_DIR=str(self.root), TMUX_TMPDIR=str(self.root),
                        PYTHONDONTWRITEBYTECODE="1")
        source = test_pause.AGENT.replace(
            "for line in sys.stdin:\n",
            "for line in sys.stdin:\n" + PROBE.replace("__CLI__", repr(str(test_pause.HGS))), 1)
        for agent in ("codex", "claude", "kimi"):
            # Model the established Kimi Code wire identifier. A fresh Kimi
            # prompt with no conversation can never be selected by a provider.
            self.script(agent, source if agent != "kimi" else source.replace(
                "sid = str(uuid.uuid4())", 'sid = "session_" + str(uuid.uuid4())'))

    def launch(self, agent, tag):
        token = uid()
        name = self.start(agent, tag, "--new", "--launch-id", token)
        binding = self.binding(name)
        self.assertEqual(binding["launch_id"], token)
        (self.root / binding["run_id"]).mkdir()
        return name

    def submit(self, name, request):
        folder = self.root / self.binding(name)["run_id"]
        (folder / "request").write_text(json.dumps(request))
        self.t("send-keys", "-t", "=" + name + ":", "provider-result", "Enter")
        return folder / "response"

    def read_response(self, file, *, error=None):
        self.wait(file.exists)
        rc, out, err = json.loads(file.read_text())
        file.unlink()
        self.assertEqual(rc, 1 if error else 0, err)
        if error is None:
            return json.loads(out)
        if error == "closed":
            self.assertEqual(json.loads(err), {"status": "closed"})
        else:
            self.assertEqual(json.loads(err)["error"], error)

    def cli(self, op, data, *, error=None, **markers):
        result = self.custody.run(
            [str(test_pause.HGS), "extension", "provider", op, "--json"],
            env=dict(self.env, **markers), cwd=self.project, input=json.dumps(data),
            capture_output=True, text=True, timeout=12)
        self.assertEqual(result.returncode, 1 if error else 0, result.stderr)
        if error is None:
            return json.loads(result.stdout)
        self.assertEqual(json.loads(result.stderr)["error"], error)

    def grant(self, package="test.probe", digest="a" * 64, project=None, generation=None):
        # Initialize this fixture's local machine identity before admission.
        self.machine = json.loads(self.hgs("graph", "snapshot", "--json"))["machine_id"]
        value = self.cli("grant", dict(package=package, sha256=digest, project=project or uid(),
                                       generation=generation or uid(), expires=int(time.time()) + 600,
                                       limit=70))
        self.assertEqual(value["owner"], self.machine)
        return dict(grant=value["grant"], key=value["key"])

    def expect(self, name, grant, request=None, digest="b" * 64):
        origin = json.loads(self.hgs("extension", "provider", "origin", name, "--json"))
        record = self.binding(name)
        for key in ("name", "launch_id", "session_id", "run_id", "conversation_id"):
            self.assertEqual(origin[key], record[key])
        self.assertTrue(origin["fingerprint"])
        self.assertEqual(origin["machine_id"], self.machine)
        lookup = dict(grant, request=request or uid(), input_sha256=digest)
        ticket = self.cli("expect", dict(lookup, origin=origin))["ticket"]
        self.assertEqual(self.cli("receipt", lookup)["status"], "waiting")
        return lookup, dict(ticket=ticket, value=42)

    def test_tool_identity(self):
        for agent in ("codex", "claude", "kimi"):
            name = self.launch(agent, "worker")
            identity = self.read_response(self.submit(name, None))
            self.assertEqual(identity["identity_source"], "process")
            binding = self.binding(name)
            for key in ("name", "session_id", "run_id", "conversation_id"):
                self.assertEqual(identity[key], binding[key])

    def test_only_the_original_worker_can_finish_the_result(self):
        grant = self.grant()
        a = self.launch("codex", "first")
        b = self.launch("claude", "second")
        c = self.launch("kimi", "third")
        for worker, peer in ((a, b), (b, c), (c, a)):
            with self.subTest(worker=worker):
                lookup, message = self.expect(worker, grant)
                record = self.binding(worker)
                self.cli("receipt", dict(lookup, key=uid()), error="authority")
                self.cli("receipt", dict(lookup, input_sha256="c" * 64), error="conflict")
                self.cli("result", message, error="result", HGS_SESSION=worker,
                         HGS_SESSION_ID=record["session_id"], HGS_RUN_ID=record["run_id"])
                self.read_response(self.submit(peer, message), error="result")
                self.assertEqual(self.cli("receipt", lookup)["status"], "waiting")
                for _ in range(2):
                    result = self.read_response(self.submit(worker, message))
                    self.assertEqual(result["status"], "confirmed")
                self.read_response(self.submit(worker, dict(message, value=13)), error="conflict")
                receipt = self.cli("receipt", lookup)
                self.assertEqual((receipt["status"], receipt["value"]), ("confirmed", 42))

        lookup, message = self.expect(a, grant)
        self.assertEqual(self.cli("revoke", grant)["status"], "revoked")
        self.read_response(self.submit(a, message), error="closed")
        self.assertEqual(self.cli("receipt", lookup), dict(status="closed", late=42, active=False))

    def test_conversation_change_invalidates_the_original_ticket(self):
        self.check_changed_conversation("claude")

    def test_new_kimi_conversation_cannot_answer_a_previous_ticket(self):
        self.check_changed_conversation("kimi")

    def check_changed_conversation(self, agent):
        name = self.launch(agent, "worker")
        grant = self.grant()
        lookup, message = self.expect(name, grant)
        before = self.binding(name)
        self.t("send-keys", "-t", "=" + name + ":", "switch", "Enter")
        self.wait(lambda: self.binding(name).get("conversation_id") not in (None, before["conversation_id"]))
        self.assertEqual(self.binding(name)["run_id"], before["run_id"])
        self.read_response(self.submit(name, message), error="result")
        self.assertEqual(self.cli("receipt", lookup)["status"], "waiting")
        self.cli("abandon", dict(lookup, input_sha256="d" * 64), error="conflict")
        self.assertEqual(self.cli("abandon", lookup)["status"], "abandoned")
        fresh, replacement = self.expect(name, grant)
        self.assertNotEqual(message["ticket"], replacement["ticket"])
        self.read_response(self.submit(name, message), error="result")
        self.assertEqual(self.cli("receipt", lookup)["status"], "abandoned")
        self.assertEqual(self.cli("receipt", fresh)["status"], "waiting")
        self.read_response(self.submit(name, dict(replacement, value=93)))
        self.assertEqual(self.cli("receipt", fresh)["value"], 93)

    def test_pending_ticket_follows_an_authentic_live_rename(self):
        old = self.launch("codex", "original")
        grant = self.grant()
        lookup, message = self.expect(old, grant)
        before = self.binding(old)
        new = "codex/p/renamed"
        self.hgs("rename", old, "--session-id", before["session_id"], new)
        current = self.binding(new)
        for key in ("launch_id", "session_id", "run_id", "conversation_id"):
            self.assertEqual(current[key], before[key])
        # A long-lived worker still has the old name in its environment.
        self.assertEqual(self.read_response(self.submit(new, message))["status"], "confirmed")
        self.assertEqual(self.cli("receipt", lookup)["value"], 42)
        fresh, replacement = self.expect(new, grant)
        self.read_response(self.submit(new, dict(replacement, value=73)))
        self.assertEqual(self.cli("receipt", fresh)["value"], 73)

    def test_resume_cannot_inherit_the_original_workers_ticket(self):
        name = self.launch("codex", "worker")
        lookup, message = self.expect(name, self.grant())
        before = self.binding(name)
        self.hgs("pause", name)
        self.resume(name)
        after = self.binding(name)
        self.assertEqual(after["session_id"], before["session_id"])
        self.assertEqual(after["conversation_id"], before["conversation_id"])
        self.assertNotEqual(after["run_id"], before["run_id"])
        (self.root / after["run_id"]).mkdir()
        self.read_response(self.submit(name, message), error="result")
        self.assertEqual(self.cli("receipt", lookup)["status"], "waiting")

    def test_four_results_share_no_terminal_and_survive_sender_exit(self):
        grants = [self.grant("test.probe"), self.grant("test.monitor")]
        # Both packages use the same local request IDs, with separate workers.
        ids = [uid(), uid()]
        pending = []
        for i in range(4):
            name = self.launch(("codex", "claude")[i % 2], f"worker-{i}")
            lookup, message = self.expect(name, grants[i // 2], ids[i % 2])
            pending.append((name, lookup, dict(message, value=41 + i)))
        hold = self.root / "hold"
        hold.touch()
        try:
            files = [self.submit(name, message) for name, _, message in pending]
            self.wait(lambda: all((path.parent / "ready").exists() for path in files))
        finally:
            hold.unlink()
        for path in files:
            self.assertEqual(self.read_response(path)["status"], "confirmed")
        for name, _, _ in pending:
            self.t("send-keys", "-t", "=" + name + ":", "exit", "Enter")

        def all_exited():
            try:
                return all(not self.binding(name).get("pid") for name, _, _ in pending)
            except FileNotFoundError:
                # A concurrent exit can move its slot between glob and read.
                return False

        self.wait(all_exited)
        for _, lookup, message in pending:
            result = self.cli("receipt", lookup)
            self.assertEqual((result["status"], result["value"]), ("confirmed", message["value"]))

    def test_restarted_relay_and_tide_pull_the_original_receipt_before_new_work(self):
        with patch.object(sys, "path", [str(test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab import channel, lab

        modules = (("codex", "examples/relay/relay.py", 1),
                   ("claude", "scripts/extensions/provider_lab/tide.py", 2))
        isolate = sys.platform == "linux" and os.environ.get("ZERUS_TEST_BWRAP") == "1"
        project = uid()
        with closing(lab.Lab(self.root / "host.db")) as host:
            for agent, source, answer in modules:
                program = test_pause.REPO / source
                name = self.launch(agent, program.stem)
                review = lab.Review("test." + program.stem, sha256(program.read_bytes()).hexdigest(),
                                    project, (("west", "a"), ("east", "b")), tuple(lab.VERSIONS), 4, 70)
                scope = host.trust(review)
                grant = self.grant(review.package, review.digest, project, str(uuid.UUID(scope)))
                with closing(channel.Worker(host, self.root, scope, program, isolate)) as worker:
                    for _ in range(10):
                        effects = []
                        worker.step(host, effects)
                        if effects and effects[0]["op"] == "send":
                            break
                    else:
                        self.fail("provider never requested a send")
                self.assertIsNotNone(worker.process.poll())
                send, = effects
                digest = sha256(json.dumps(send, sort_keys=True).encode()).hexdigest()
                lookup, message = self.expect(name, grant, digest=digest)
                self.read_response(self.submit(name, dict(message, value=answer)))

                # The trusted host associates the native lookup with the exact
                # pending request. Never pass the grant key to the provider.
                direct = host.connect(scope)
                calls = []

                def recover(request):
                    if not calls:
                        self.assertEqual(request, {"op": "receipt", "request": send})
                        reply = self.cli("receipt", lookup)
                        self.assertEqual(reply, dict(status="confirmed", value=answer, active=True))
                        self.assertTrue(host.result(scope, send["session"], send["id"], reply["value"]))
                    elif request["op"] in lab.EFFECTS:
                        self.assertNotEqual(request["id"], send["id"])
                    calls.append(request)
                    return direct(request)

                def connect(generation):
                    self.assertEqual(generation, scope)
                    return recover

                with closing(channel.Worker(host, self.root, scope, program, isolate)) as restarted:
                    effects = []
                    with patch.object(host, "connect", connect):
                        report = restarted.step(host, effects)
                self.assertTrue(calls)
                if program.stem == "relay":
                    self.assertIn("phase=implement", effects[0]["text"])
                else:
                    self.assertEqual((report["completed"], report["healthy"]), (1, 0))
                self.assertEqual(self.cli("revoke", grant)["status"], "revoked")


if __name__ == "__main__":
    unittest.main()
