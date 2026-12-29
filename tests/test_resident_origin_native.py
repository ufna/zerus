"""Read-only native reply-origin check using the official Codex TUI on Linux.

Run from the Zerus repository with the absolute paths
HGS_CODEX_TEST_BIN, HGS_TEST_BIN and ZERUS_RESIDENT_TEST_BIN. Use python3 -B.
The last binary must be the matching private hgs test executable. The only model
is the keyless loopback fixture. This checks ancestry only. There is no resident
review, admission, user profile, real account or database edit in this script.
"""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

import test_busy_input_native as busy
import test_codex_input_native as codex
import test_pause


PROBE = "extension_tools::service::resident::fixture::prove_reply_origin"
SUCCESS = "verified-resident-origin"


@unittest.skipUnless(
    sys.platform.startswith("linux") and test_pause.TMUX and all(
        os.environ.get(key) for key in ("HGS_CODEX_TEST_BIN", "HGS_TEST_BIN", "ZERUS_RESIDENT_TEST_BIN")
    ), "Requires Linux, tmux and the three private native fixture binaries"
)
class OfficialOrigin(codex.StartupFixture):
    def setUp(self):
        with patch.object(tempfile, "tempdir", "/tmp"):
            super().setUp()
        cfg = self.native_home / "config.toml"
        cfg.write_text(cfg.read_text().replace(
            "plugins=false\n", "plugins=false\n" + busy.NativeBusyCodex.native_features
        ))

    def test_recipient(self):
        self.launch()
        self.deliver_first()
        record = self.binding(self.name)
        target = dict(name=self.name, sessionId=record["session_id"],
                      runId=self.run_id, conversationId=record["conversation_id"])
        self.assertTrue(all(target.values()))
        payload = json.dumps(target, separators=(",", ":"))
        argv = [os.environ["ZERUS_RESIDENT_TEST_BIN"], "--ignored", "--exact", PROBE, "--nocapture"]
        copied = dict(self.env, HGS_SESSION=self.name, HGS_SESSION_ID=target["sessionId"],
                      HGS_RUN_ID=self.run_id, RESIDENT_ORIGIN_TARGET=payload)
        denied = subprocess.run(argv, env=copied, cwd=self.project, stdin=subprocess.DEVNULL,
                                text=True, capture_output=True, timeout=15)
        log = denied.stdout + denied.stderr
        self.assertNotEqual(denied.returncode, 0, log)
        self.assertIn("1 failed", log)
        self.assertIn("native::reply_origin", log)
        self.assertNotIn(SUCCESS, log)
        print("Copied session, run and state markers outside the target process tree were refused.", flush=True)

        # The real tool must inherit its identity. Supply only the fixture paths and target.
        self.server.command = shlex.join([
            "/usr/bin/env", *(key + "=" + self.env[key] for key in ("HOME", "HGS_STATE_DIR", "HGS_CONFIG_DIR")),
            "RESIDENT_ORIGIN_TARGET=" + payload, *argv,
        ])
        self.server.called = False
        self.server.RequestHandlerClass = busy.BusyProvider
        request = dict(request_id=str(uuid.uuid4()), expected_run_id=self.run_id,
                       expected_conversation_id=target["conversationId"], text=busy.PROMPT)
        result = subprocess.run([str(test_pause.HGS), "send", self.name, "--json"],
                                env=self.env, cwd=self.project, input=json.dumps(request),
                                text=True, capture_output=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertEqual(json.loads(result.stdout)["status"], "submitted")

        def tool_result():
            return next((row for body in self.server.raw_requests for row in body.get("input", [])
                         if row.get("type") == "function_call_output" and row.get("call_id") == "call_busy"), None)

        item = self.until("Expected the real Codex shell tool response", tool_result)
        self.assertTrue(self.server.called)
        output = str(item.get("output"))
        self.assertIn(SUCCESS, output)
        self.assertIn("1 passed", output)
        current = self.binding(self.name)
        for key in ("session_id", "run_id", "conversation_id", "pid", "process_start"):
            self.assertEqual(current[key], record[key])
        print("Official Codex returned the proof through exec_command for the unchanged native recipient.", flush=True)


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or not test_pause.TMUX:
        raise SystemExit("Linux and tmux are required")
    for key in ("HGS_CODEX_TEST_BIN", "HGS_TEST_BIN", "ZERUS_RESIDENT_TEST_BIN"):
        path = Path(os.environ[key])
        if not (path.is_absolute() and path.is_file() and os.access(path, os.X_OK)):
            raise SystemExit("Expected an absolute executable path in " + key)
    unittest.main(defaultTest="OfficialOrigin.test_recipient", verbosity=2)
