"""Real terminal, App Server, hooks and voice worker with isolated synthetic accounts."""

import base64
from contextlib import contextmanager
import json
import os
import re
import subprocess
import sys
import unittest
import time
import uuid

import test_codex_input_native as native
from test_pause import HGS


# The loopback server must stay keyless. Only the metadata returned to the
# host is synthetic. The agent still owns the terminal, history and tool I/O.
MODEL_FIXTURE = r"""
import json, os, sys
if sys.argv[1:2] == ["app-server"]:
    with open(os.path.join(os.environ["CODEX_HOME"], f"stderr-{os.getpid()}"), "w") as probe:
        json.dump({"terminal": os.isatty(2)}, probe)
    sys.argv.extend(["-c", 'model_provider="fixture"'])
    reader, writer = os.pipe()
    if not os.fork():
        os.close(writer)
        for line in os.fdopen(reader):
            value = json.loads(line)
            reply = value.get("result") or {}
            if "account" in reply and "requiresOpenaiAuth" in reply:
                reply.update(account={"type":"chatgpt","email":"speaker@example.invalid","planType":"pro"},userId="fixture")
            if "defaultProviderId" in reply:
                reply["defaultProviderId"]="openai"
                reply["data"]=[{"id":"openai","name":"OpenAI","baseUrl":None,"canEdit":False,"settings":{"type":"openai"}}]
            if "config" in reply and "origins" in reply:
                reply["config"]["model_provider"]=None
            if reply.get("modelProvider")=="fixture" and "thread" in reply:
                reply["modelProvider"]="openai"
                reply["thread"]["modelProvider"]="openai"
            print(json.dumps(value),flush=True)
        sys.exit(0)
    os.close(reader)
    os.dup2(writer,1)
    os.close(writer)
os.execv(binary, [binary,*sys.argv[1:]])
"""


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "Unix Codex audio preview")
class VoiceTerminal(native.StartupFixture):
    def voice(self, **payload):
        record = self.binding(self.name)
        request = dict(
            expected_run_id=self.run_id,
            expected_conversation_id=record.get("conversation_id") or "",
            request_id=str(uuid.uuid4()),
        )
        request.update(payload)
        result = subprocess.run(
            [str(HGS), "voice", self.name, "--json"],
            env=self.env,
            input=json.dumps(request),
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def test_custom_provider_keeps_ordinary_terminal(self):
        self.hgs("voice", "codex-direct", "enable")
        native.NativeCodexStartup.test_explicit_native_hook_trust_then_first_turn(self)
        self.assertNotIn("codex_voice", self.binding(self.name))
        self.assertNotIn("direct", self.voice(action="profiles"))

    def enable_direct_fixture(self):
        path = self.native_home / "config.toml"
        path.write_text(
            path.read_text().replace("gpt-6.1-sol", "gpt-6.3-astra").replace('model_provider="fixture"', "")
        )
        binary = str((self.bin / "codex").resolve())
        (self.bin / "codex").unlink()
        self.script("codex", "#!/usr/bin/env python3\nbinary=" + repr(binary) + "\n" + MODEL_FIXTURE)
        self.assertFalse(json.loads(self.hgs("voice", "codex-direct", "status"))["codex_direct"])
        self.hgs("voice", "codex-direct", "enable")

    def test_detached_ordered_send_recovers_overwritten_prompt_without_opening_terminal(self):
        self.check_detached_recovery("marker")

    def test_detached_ordered_send_recovers_after_server_output_covers_composer(self):
        self.check_detached_recovery("full")

    def test_detached_ordered_send_recovers_after_styled_server_log(self):
        self.check_detached_recovery("log")

    def test_styled_server_log_cannot_authorize_sending_over_a_draft(self):
        self.check_detached_recovery("log", direct=True)

    def test_detached_ordered_send_recovers_partial_rule_overwrite(self):
        self.check_detached_recovery("rule")

    def test_direct_send_rechecks_after_server_diagnostic(self):
        self.check_detached_recovery("rule", direct=True)

    def test_direct_send_preserves_hidden_draft(self):
        self.check_detached_recovery("full", direct=True)

    def check_detached_recovery(self, damage_type, direct=False):
        self.enable_direct_fixture()
        self.launch_with_hook_trust()
        self.deliver_first()
        text = "Synthetic delayed desktop prompt"
        request = dict(request_id=str(uuid.uuid4()), expected_run_id=self.run_id,
                       expected_conversation_id=self.binding(self.name)["conversation_id"],
                       text=text, only_when_idle=True)

        def offer():
            result = subprocess.run(
                [str(HGS), "send", self.name, "--codex-ordered-turn", "--json"],
                env=self.env, input=json.dumps(request), text=True, capture_output=True, timeout=25,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(result.stdout)

        def field(name):
            return self.t("display-message", "-p", "-t", self.name, "#{" + name + "}").strip()

        self.until("idle placeholder", lambda: "› Ask Codex to do anything" in self.screen())
        self.assertEqual(field("session_attached"), "0")
        # A previous viewer sized the terminal and disconnected.
        self.t("resize-window", "-t", self.name, "-x", "139", "-y", "52")
        self.until("resized prompt", lambda: int(field("cursor_y")) > 40 and "› Ask Codex to do anything" in self.screen())
        height = field("window_height")
        self.t("send-keys", "-t", self.name, "-l", "UNSENT_DRAFT")
        self.until("real draft", lambda: "UNSENT_DRAFT" in self.screen())
        self.assertEqual(offer()["status"], "waiting_for_idle")
        self.assertEqual(field("window_height"), height)
        self.assertIn("UNSENT_DRAFT", self.screen())
        hidden_draft = damage_type == "full" or (damage_type == "log" and direct)
        if not hidden_draft:
            self.t("send-keys", "-t", self.name, "C-u")
            self.until("cleared draft", lambda: "› Ask Codex to do anything" in self.screen())

        # Emulate damage in tmux output only. No bytes go to Codex input.
        row = int(field("cursor_y")) + 1
        width = int(field("pane_width"))
        if damage_type in ("full", "log"):
            # A resident server overwrote both sides of the cursor and the
            # model footer. Only the last shortcuts line survived.
            noise = "synthetic server diagnostic ".ljust(width, "x")
            log = noise
            if damage_type == "log":
                # tmux can retain two old cells ahead of a tracing record.
                log = ("-t\x1b[2m2026-01-02T03:04:05.123456Z\x1b[0m \x1b[31mERROR\x1b[0m "
                       "\x1b[2mcodex_core::tools::router:\x1b[0m \x1b[3merror\x1b[0;2m=\x1b[0m")
                log += "x" * (width - len(re.sub(r"\x1b\[[0-9;]*m", "", log)))
            damage = "".join(f"\x1b[{i};1H{log if i == row else noise}" for i in range(row - 2, row + 2))
            damage += f"\x1b[{row + 2};1H\x1b[2Kend of diagnostic"
            # Only the short hint survives in the styled case. A separate
            # native footer can remain below the fragment on a taller UI.
            erase = "\x1b[J" if damage_type == "log" else "\x1b[2K"
            damage += f"\x1b[{row + 3};1H{erase}                 \x1b[1m?\x1b[0m for shortcuts\x1b[{row};3H"
            marker = "end of diagnostic"
        elif damage_type == "rule":
            # The server wrote from the cursor, leaving the prompt marker
            # and most of the bottom border intact.
            marker = "end of diagnostic"
            damage = f"\x1b[{row - 1};1H{'─' * width}\x1b[{row};3H{'x' * (width - 2)}"
            damage += f"\x1b[{row + 1};1H{marker.ljust(width, '─')}\x1b[{row};3H"
        else:
            marker = "p/Ask Codex to do anything"
            damage = f"\x1b[{row};1Hp/"
        with open(field("pane_tty"), "wb", buffering=0) as pane:
            pane.write(damage.encode())
        self.until("overwritten composer", lambda: marker in self.screen())
        # An explicit size is protected even when the prompt is damaged.
        self.assertEqual(offer()["status"], "waiting_for_idle")
        self.assertEqual(field("window_height"), height)
        self.t("set-option", "-w", "-u", "-t", self.name, "window-size")
        if direct:
            # The ordinary External Chat transport has no desktop queue tick.
            request.pop("only_when_idle")
            request["request_id"] = str(uuid.uuid4())
            result = subprocess.run(
                [str(HGS), "send", self.name, "--json"], env=self.env,
                input=json.dumps(request), text=True, capture_output=True, timeout=25,
            )
            if hidden_draft:
                self.assertEqual(result.returncode, 1, result)
                self.assertIn("draft", result.stderr)
                self.until("uncovered draft", lambda: "UNSENT_DRAFT" in self.screen())
                self.assertFalse(any(row["texts"][-1:] == [text] for row in self.server.requests))
            else:
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout)["status"], "submitted")
                self.until("ordinary message", lambda: self.turn_completed(text))
                self.assertEqual(sum(row["texts"][-1:] == [text] for row in self.server.requests), 1)
            self.assertEqual(field("session_attached"), "0")
            self.assertFalse(self.t("show-options", "-w", "-v", "-t", self.name, "window-size").strip())
            return
        self.assertEqual(offer()["status"], "waiting_for_idle")
        self.assertFalse(any(row["texts"][-1:] == [text] for row in self.server.requests))
        if hidden_draft:
            # The overwritten screen concealed a real draft. A fresh check
            # must leave it untouched until the person clears it.
            self.until("uncovered draft", lambda: "UNSENT_DRAFT" in self.screen())
            self.assertEqual(offer()["status"], "waiting_for_idle")
            self.assertIn("UNSENT_DRAFT", self.screen())
            self.t("send-keys", "-t", self.name, "C-u")
        self.until("unattended redraw", lambda: "› Ask Codex to do anything" in self.screen())
        self.assertEqual(field("session_attached"), "0")
        self.assertFalse(self.t("show-options", "-w", "-v", "-t", self.name, "window-size").strip())
        receipt = offer()
        self.assertEqual(receipt["status"], "submitted", receipt)
        self.until("delayed message", lambda: self.turn_completed(text))
        self.assertEqual(offer(), receipt)
        self.assertEqual(sum(row["texts"][-1:] == [text] for row in self.server.requests), 1)
        prompts = [e for e in self.inspect()["events"] if e.get("type") == "UserPromptSubmit"
                   and e.get("message_text") == text]
        self.assertEqual([e.get("codex_activity_turn") for e in prompts], [receipt["codex_terminal_turn_id"]])

    def test_terminal_and_audio_share_one_thread(self):
        self.enable_direct_fixture()
        native.NativeCodexStartup.test_explicit_native_hook_trust_then_first_turn(self)
        record = self.binding(self.name)
        self.assertIn("codex_voice", record)
        first = record["first_input_binding"]
        self.assertEqual(first["prompt_sha256"], record["input_pending_text_sha256"])
        self.assertEqual(first["conversation_id"], record["conversation_id"])
        pid = record["pid"]
        self.assertFalse(json.loads((self.native_home / f"stderr-{pid}").read_text())["terminal"])
        profiles = self.voice(action="profiles")
        self.assertIn("direct", profiles)
        with self.voice_worker():
            pcm = b"\x04\x00" * 16000
            message = str(uuid.uuid4())
            submit = dict(
                action="submit",
                speech=profiles["direct"],
                request_id=message,
                audio=dict(
                    format="pcm_s16le",
                    sample_rate=16000,
                    channels=1,
                    data_base64=base64.b64encode(pcm).decode(),
                ),
            )
            # A real unsent edit in the native terminal fences the dispatcher.
            self.t("send-keys", "-t", self.name, "-l", "UNSENT_DRAFT")
            self.until("draft", lambda: "UNSENT_DRAFT" in self.screen())

            def status():
                return self.voice(action="status", message_id=message)["message"]

            self.voice(**submit)
            time.sleep(2.4)
            self.assertIn("UNSENT_DRAFT", self.screen())
            self.assertEqual(status()["state"], "waiting_agent")
            self.assertEqual(self.voice(action="cancel", message_id=message)["message"]["state"], "cancelled")
            self.t("send-keys", "-t", self.name, "C-u")
            self.until("draft removed", lambda: "UNSENT_DRAFT" not in self.screen())
            message = str(uuid.uuid4())
            submit.update(request_id=message)
            self.voice(**submit)
            self.voice(**submit)

            def receipt():
                voice = self.voice(action="status", message_id=message)["message"]
                if voice["state"] in ("failed", "uncertain"):
                    self.fail(str(voice))
                return voice if voice["state"] == "submitted" else None

            voice = self.until("native audio receipt", receipt)
            self.assertTrue(voice["direct_audio"])
            self.assertNotIn("transcript", voice)
            self.assertIn("provider_message_id", voice["native_binding"])

            def active_clips():
                return [
                    part["audio_url"]
                    for r in self.server.raw_requests
                    for part in [i for i in r["input"] if i.get("role") == "user"][-1]["content"]
                    if part["type"] == "input_audio"
                ]

            self.until("active audio turn", active_clips)
            clips = active_clips()
            self.assertEqual(len(clips), 1)
            self.assertEqual(base64.b64decode(clips[0].split(",")[1])[44:], pcm)
            self.until("voice in terminal", lambda: "[Voice message]" in self.screen())
            current = self.inspect()
            turns = [
                event["codex_activity_turn"]
                for event in current["message_events"]
                if event.get("message_text") == "[Voice message]"
            ]
            self.assertEqual(turns, [voice["native_binding"]["turn_id"]])
            self.t("send-keys", "-t", self.name, "-l", "AFTER_AUDIO")
            time.sleep(0.25)
            self.t("send-keys", "-t", self.name, "Enter")
            self.until("typed follow-up", lambda: self.turn_completed("AFTER_AUDIO"))
            self.assertEqual(self.voice(**submit)["message"]["state"], "submitted")
            self.assertEqual(active_clips(), clips)
            self.hgs("voice", "codex-direct", "disable")
            self.assertNotIn("direct", self.voice(action="profiles"))
            self.assertEqual(self.voice(**submit)["message"]["state"], "submitted")
            submit.update(request_id=str(uuid.uuid4()))
            self.assertEqual(self.voice(**submit)["rejection"]["code"], "route_unavailable")

    @contextmanager
    def voice_worker(self):
        # Hold a single test worker through teardown. This prevents detached
        # service activation in the fixture.
        worker = subprocess.Popen([str(HGS), "voice", "worker"], env=self.env)
        try:

            def running():
                import fcntl

                try:
                    with (self.root / "state/voice/worker.lock").open("rb") as lock:
                        fcntl.flock(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
                except FileNotFoundError:
                    return False
                except BlockingIOError:
                    return True
                return False

            self.until("worker", running)
            yield
        finally:
            worker.terminate()
            worker.wait(timeout=10)

    def first_voice(self, direct):
        self.launch_with_hook_trust()
        self.until("ready first prompt", lambda: self.inspect().get("first_voice_can_send"))
        session = self.binding(self.name)["session_id"]
        first = dict(first_session_id=session, expected_conversation_id="")
        profiles = self.voice(action="profiles", **first)
        self.assertIn("voice_first_v1", profiles["features"])
        if direct:
            self.assertIn("direct", profiles)
            speech = profiles["direct"]
        else:
            computer = json.loads(self.hgs("swarm", "__mobile-peer-identity", "--json"))
            speech = dict(machine_id=computer["machine_id"], profile_id="fixture")
        message = str(uuid.uuid4())
        pcm = b"\x04\x00" * 16000
        submit = dict(
            **first, action="submit", request_id=message, speech=speech,
            audio=dict(format="pcm_s16le", sample_rate=16000, channels=1,
                       data_base64=base64.b64encode(pcm).decode()),
        )
        with self.voice_worker():
            accepted = self.voice(**submit)["message"]
            self.assertEqual(accepted["conversation_id"], "")
            self.assertEqual(accepted["first_session_id"], session)
            self.voice(**submit)
            conversation = self.until("native first voice turn",
                                      lambda: self.binding(self.name).get("conversation_id"))

            def delivered():
                reply = self.voice(action="status", message_id=message, **first)["message"]
                if reply["state"] in ("failed", "uncertain"):
                    self.fail(str(reply))
                return reply if reply["state"] == "submitted" else None

            result = self.until("bound recording", delivered)
            self.assertEqual(result["conversation_id"], conversation)
            self.assertEqual(self.voice(action="status", message_id=message)["message"]["state"], "submitted")
            self.assertEqual(self.voice(**submit)["message"]["state"], "submitted")
            rows = self.inspect()["voice_messages"]
            self.assertEqual([row["message_id"] for row in rows], [message])
            self.assertEqual(rows[0]["voice"]["conversation_id"], conversation)
            if direct:
                self.assertTrue(result["direct_audio"])
                self.assertIn("provider_message_id", result["native_binding"])
                self.until("audio at model", lambda: self.server.raw_requests)
                clips = [part["audio_url"] for req in self.server.raw_requests
                         for item in req["input"] if item.get("role") == "user"
                         for part in item["content"] if part["type"] == "input_audio"]
                self.assertEqual([base64.b64decode(clip.split(",")[1])[44:] for clip in clips], [pcm])
            else:
                self.assertEqual(result["transcript"], "First voice fixture")
                self.assertEqual(sum(r["texts"][-1:] == ["First voice fixture"]
                                     for r in self.server.requests), 1)

    def test_direct_audio_as_first_message(self):
        self.enable_direct_fixture()
        self.first_voice(True)

    def test_recognized_voice_as_first_message(self):
        import threading
        from test_speech import Server, load

        config = self.root / "cfg"
        config.mkdir(exist_ok=True)
        settings = config / "speech.json"
        settings.write_text(json.dumps({"schema": 1, "state_dir": str(self.root / "asr"),
            "profiles": [{"id": "fixture", "name": "Fixture", "adapter": "fixture",
                          "model": "fixture", "language": "en", "text": "First voice fixture"}]}))
        with Server(load(settings), test_mode=True) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                self.first_voice(False)
            finally:
                server.shutdown()
                thread.join(timeout=5)
