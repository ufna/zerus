"""Opt-in Linux desktop latency trial. Use a disposable synthetic catalog only.

ZERUS_RESIDENT_LOAD=1 HGS_TEST_BIN=/path/to/hgs python3 -B tests/test_resident_load.py
Set ZERUS_RESIDENT_LOAD=relay for two sessions and change the observer only.
Requires tmux and clang with a wasm32 backend. No frontend or live accounts.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
import math
import os
import runpy
import shutil
import sqlite3
import subprocess
import sys
import time
import unittest

import hook_caller_fixtures
import test_pause
import test_resident_service
from test_resident_input import ResidentHarness


HGS = test_pause.HGS
SAVED = 20_000
TRANSITIONS = 40
TICKS = 12
INTERVAL = 0.1
BENCH = test_pause.REPO / "scripts/bench"


def elapsed(start):
    return (time.monotonic() - start) * 1000


def distribution(values):
    samples = sorted(values)
    return dict(n=len(samples), **{
        f"p{q}": round(samples[math.ceil(q / 100 * len(samples)) - 1], 2)
        for q in (50, 95, 99, 100)
    })


@unittest.skipUnless(os.environ.get("ZERUS_RESIDENT_LOAD") in ("1", "relay")
                     and sys.platform.startswith("linux") and test_pause.TMUX
                     and shutil.which("clang") and os.environ.get("HGS_TEST_BIN"),
                     "requires explicit Linux resident load trial")
class ResidentLoad(ResidentHarness):
    call = test_resident_service.ResidentTrial.call

    def actor(self):
        p = subprocess.run([HGS, "desktop", "status", "--json"], cwd=self.root, env=self.env,
                           capture_output=True, timeout=8, check=True)
        status = json.loads(p.stdout)
        if status["running"]:
            self.assertEqual(status["lifecycle"]["pid"], self.service.pid)
        return status["running"]

    def wait_for(self, check, timeout=15):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            self.assertIsNone(self.service.poll())
            value = check()
            if value:
                return value
            time.sleep(.005)
        self.fail(f"Timeout waiting for {check.__name__}")

    def visible(self, activity):
        row = self.db.execute("""
            SELECT json_extract(r.json,'$.activity'), g.rows
            FROM desktop_catalog_sources s
            JOIN desktop_catalog_generations g ON g.id=s.visible
            JOIN desktop_catalog_rows r ON r.generation=g.id AND r.key=?
            WHERE s.computer='' AND s.complete=1""", (self.key,)).fetchone()
        return row == (activity, SAVED + len(self.logs))

    def ping_series(self):
        # Include process startup, the real actor exchange and response parsing.
        result = []
        start = time.monotonic()
        for i in range(TICKS):
            time.sleep(max(0, start + i * INTERVAL - time.monotonic()))
            tick = time.monotonic()
            self.assertTrue(self.actor())
            result.append(elapsed(tick))
        time.sleep(max(0, start + TICKS * INTERVAL - time.monotonic()))
        return result

    def transition(self, activity):
        # Send only to this fixture's original scripted producer. Never call
        # Harness.binding in the timed loop: it walks the saved catalog.
        self.assertTrue(self.native_hook_socket.is_socket())
        event = dict(session_id=self.record["conversation_id"],
                     transcript_path=self.record["transcript"], cwd=str(self.project),
                     hook_event_name="UserPromptSubmit" if activity == "busy" else "Stop")
        start = time.monotonic()
        hook_caller_fixtures.run(self, event, self.hook_env).check_returncode()
        self.wait_for(lambda: self.visible(activity))
        return elapsed(start)

    def tab(self, activity):
        def updated():
            entry = self.call()[self.spec["id"]]
            self.assertNotEqual(entry["status"], "fault")
            self.assertIsNone(entry["pending"])
            if self.relay:
                # The supervisor discovers a new registry asynchronously.
                # Require the primary to be idle in every measured sample.
                if (entry["status"] == "idle" and entry["watch"][0]["status"] == activity
                        and entry["tab"]["rows"][1]["value"] == activity.title()):
                    return entry["pin"]
            elif entry["status"] == activity and entry["tab"]["rows"][0]["value"] == activity.title():
                return entry["pin"]
            time.sleep(.08)
        return self.wait_for(updated)

    def measure(self, count, pin=None):
        pings, changes = [], []
        with ThreadPoolExecutor(max_workers=1) as pool:
            for i in range(count):
                current = "idle" if i % 2 else "busy"
                series = pool.submit(self.ping_series)
                changes.append(self.transition(current))
                pings.extend(series.result(timeout=20))
                if pin is not None:
                    new = self.tab(current)
                    self.assertEqual(new["generation"], pin["generation"])
                    self.assertGreater(new["revision"], pin["revision"])
                    pin = new
        return pings, changes, pin

    def test_desktop(self):
        host = test_resident_service.digest(HGS)
        self.env = {k: v for k, v in self.env.items() if not k.startswith(("XDG_", "ZERUS_"))
                    and k not in ("DISPLAY", "WAYLAND_DISPLAY", "DEEPSEEK_HOME")}
        self.env.update(XDG_RUNTIME_DIR=str(self.root), TMPDIR=str(self.root),
                        ZERUS_CLIENT_HEADLESS="1", DBUS_SESSION_BUS_ADDRESS="unix:path=" + str(self.root / "no-bus"))
        self.relay = os.environ["ZERUS_RESIDENT_LOAD"] == "relay"
        if self.relay:
            self.spec, _, self.record, *self.logs = test_resident_service.ResidentTrial.relay_pair(self)
            target, = self.spec["grants"][test_resident_service.WATCH]
            name = target["name"]
        else:
            name, self.record, target, log, _, _ = self.prepare()
            self.logs = [log]
            shift = self.root / "shift.wasm"
            subprocess.run(["sh", test_pause.REPO / "examples/shift-service/build.sh", shift],
                           env=self.env, cwd=self.root, check=True, timeout=30)
            self.spec = dict(id="shift.desk", module=str(shift),
                             sha256=test_resident_service.digest(shift), target=target,
                             grants={"session.observe/1": True, "session.send.review/1": False})
        self.key = "run:" + target["runId"]
        self.hook_env = dict(self.env, HGS_SESSION=name, HGS_RUN_ID=target["runId"], HGS_TEST_BIN=str(HGS))
        self.native_hook_socket = hook_caller_fixtures.scripted_path(self.root, target["runId"])
        self.assertTrue(self.native_hook_socket.is_socket())
        runpy.run_path(str(BENCH / "search-scale.py"))["generate"](
            self.root, SAVED, 0, with_jobs=False, distinct_transcripts=True)
        process = runpy.run_path(str(BENCH / "live-status.py"))["process"]
        with process(self, [HGS, "desktop", "serve", "--background"]) as (self.service, _):
            self.wait_for(self.actor, 45)
            path = self.root / "state/desktop/state.sqlite3"
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as self.db:
                self.wait_for(lambda: self.visible("idle"), 180)
                print(f"Verified {SAVED + len(self.logs):,} catalog rows", flush=True)
                self.assertEqual(self.call(), {})
                self.transition("busy")
                self.transition("idle")
                before = self.measure(TRANSITIONS // 2)
                self.transition("busy")
                self.call("install", **self.spec)
                # Pause the guest's send workflow only. Its Wasm status handler
                # must still commit a new view on every measured transition.
                pin = self.tab("busy")
                if not self.relay:
                    self.call("act", pin=pin, id=1)
                self.transition("idle")
                active = self.measure(TRANSITIONS, self.tab("idle"))
                disabled = self.call("revoke", pin=active[2])[self.spec["id"]]
                self.assertEqual(self.call("retire", pin=disabled["pin"]), {})
                after = self.measure(TRANSITIONS // 2)
                for log in self.logs:
                    self.assertEqual(log.read_bytes(), b"")
                metrics = {
                    "desktop_status_ms": 0,
                    "hook_to_visible_ms": 1,
                }
                self.assertEqual(host, test_resident_service.digest(HGS))
                report = dict(saved=SAVED, live=len(self.logs), wasm_transitions=len(active[1]), host_sha256=host,
                              sample_interval_ms=round(INTERVAL * 1000))
                report["relay_sha256" if self.relay else "shift_sha256"] = self.spec["sha256"]
                for key, index in metrics.items():
                    report[key] = dict(before=distribution(before[index]), after=distribution(after[index]),
                                       baseline=distribution(before[index] + after[index]),
                                       active=distribution(active[index]))
                print(json.dumps(report, sort_keys=True), flush=True)


if __name__ == "__main__":
    unittest.main()
