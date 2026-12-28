"""Resident service trial using real desktop supervision and an isolated scripted Codex.

Set HGS_TEST_BIN to the Linux CLI. Optionally point ZERUS_PULSE_WASM at a second
author's observation-only guest and ZERUS_RESIDENT_CAPTURE at a new JSON file.
Set ZERUS_RESIDENT_TEST_BIN to the matching Rust test binary to exercise a
confirmed blank start and a separate read-only handover in the private fixture.
"""
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import time
import unittest
import uuid

import test_pause
from test_resident_input import ResidentHarness, TEST_BIN

HGS = test_pause.HGS
STARTER = "example.starter"
CONFIRMED_START = "extension_tools::service::resident::fixture::confirmed_start"
CONFIRMED_FOLLOW = "extension_tools::service::resident::fixture::confirmed_follow"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def encoded(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode()


@unittest.skipUnless(sys.platform.startswith("linux") and test_pause.TMUX and shutil.which("clang")
                     and os.environ.get("HGS_TEST_BIN"), "requires Linux, tmux, wasm clang and hgs")
class ResidentTrial(ResidentHarness):
    @contextmanager
    def supervisor(self):
        with subprocess.Popen([HGS, "desktop", "serve", "--background"], env=self.env,
                              cwd=self.root, pass_fds=(self.custody.writer,),
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE, text=True) as process:
            try:
                yield
            finally:
                if process.poll() is None:
                    process.terminate()
                try:
                    _, err = process.communicate(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.communicate()
                    raise
                self.assertEqual(process.returncode, 0, err)

    def call(self, op="list", *, error=None, **args):
        p = subprocess.run([HGS, "extension", "resident"], input=json.dumps(dict(op=op, **args)),
                           env=self.env, cwd=self.root, capture_output=True, text=True, timeout=8)
        if error:
            self.assertEqual(p.returncode, 1, (op, p.stderr))
            self.assertEqual(json.loads(p.stderr)["error"], error)
            return
        self.assertEqual(p.returncode, 0, (op, p.stderr))
        self.assertNotIn("Private fixture", p.stdout)
        return {s["id"]: s for s in json.loads(p.stdout)["entries"]}

    def until(self, condition, service="shift.desk"):
        end = time.monotonic() + 15
        while time.monotonic() < end:
            entries = self.call()
            self.assertTrue(all(e["status"] != "fault" for e in entries.values()), entries)
            if condition(entries[service], entries.get("example.pulse")):
                return entries[service]
            time.sleep(.10)
        self.fail(f"Services did not advance: {entries}")

    def starter_spec(self, target):
        module = self.root / "starter.wasm"
        subprocess.run(["sh", test_pause.REPO / "examples/session-starter/build.sh", module],
                       check=True, env=self.env, cwd=self.root, timeout=20)
        return dict(id=STARTER, module=str(module), sha256=digest(module), target=target,
                    grants={"session.observe/1": True, "session.send.review/1": False,
                            "session.start.review/1": True})

    def starter_idle(self):
        return self.until(lambda entry, _: entry["status"] == "idle", STARTER)

    def confirm(self, op, request):
        test = {"start": CONFIRMED_START, "follow": CONFIRMED_FOLLOW}[op]
        (self.root / f"resident-{op}.json").write_bytes(encoded(dict(op=op, **request)))
        env = dict(self.env, RESIDENT_FIXTURE_TMUX=test_pause.TMUX, HGS_TEST_BIN=str(HGS))
        result = subprocess.run([Path(TEST_BIN).resolve(), "--exact", test, "--ignored", "--nocapture"],
                                stdin=subprocess.DEVNULL, env=env, cwd=self.root, capture_output=True,
                                text=True, pass_fds=(self.custody.writer,), timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("1 passed", result.stdout)

    def propose_start(self, spec):
        idle = self.starter_idle()
        self.assertIsNone(idle["pending"])
        self.assertEqual(idle["page"]["actions"], [{"id": 1, "label": "Prepare session"}])
        entry = self.call("act", pin=idle["pin"], id=1)[STARTER]
        pending = entry["pending"]
        self.assertEqual(set(pending), {"token", "text", "start"})
        self.assertEqual(pending["text"], "Open a blank Codex session for a second opinion.")
        token = str(uuid.UUID(pending["token"]))
        start = pending["start"]
        self.assertEqual(set(start), {"folder", "account", "tag", "directory"})
        self.assertEqual(start["folder"], str(self.project.resolve()))
        self.assertEqual(start["account"], "native-codex")
        self.assertEqual(start["tag"], "service-" + token)
        directory = start["directory"]
        self.assertEqual(directory["device"], self.project.stat().st_dev)
        self.assertEqual(directory["inode"], self.project.stat().st_ino)
        if directory["birth"] is not None:
            seconds, nanos = directory["birth"]
            self.assertIsInstance(seconds, int)
            self.assertTrue(0 <= nanos < 1_000_000_000)
        self.assertFalse(entry["admitted"])
        self.assertEqual(entry["page"]["actions"], [])
        return dict(pin=entry["pin"], review=dict(id=STARTER, sha256=spec["sha256"],
                                                  target=spec["target"], **pending))

    def test_start_requires_desktop_review(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, save = self.prepare()
        before = (self.root / "argv.jsonl").read_bytes()
        spec = self.starter_spec(target)
        invalid = {"session.observe/1": True, "session.send.review/1": False,
                   "session.start.review/1": False, "session.follow.review/1": True}
        self.call("install", error="grant", **dict(spec, grants=invalid))
        # A message grant cannot stand in for permission to propose a start.
        self.call("install", **dict(spec, grants={"session.observe/1": True,
                                                "session.send.review/1": True}))
        with self.supervisor():
            idle = self.starter_idle()
            self.call("act", pin=idle["pin"], id=1, error="grant")
            self.assertIsNone(self.call()[STARTER]["pending"])
            revoked = self.call("revoke", pin=idle["pin"])[STARTER]
            self.call("retire", pin=revoked["pin"])
        self.call("install", **spec)
        with self.supervisor():
            idle = self.starter_idle()
            save(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, _: s["status"] == "busy", STARTER)
            self.assertEqual(busy["page"]["actions"], [])
            self.call("act", pin=idle["pin"], id=1, error="stale")
            self.call("act", pin=busy["pin"], id=1, error="command")
            save(record)
            idle = self.starter_idle()
            original = self.root / "original-folder"
            self.project.rename(original)
            self.project.mkdir()
            try:
                self.call("act", pin=idle["pin"], id=1, error="target")
                self.assertIsNone(self.call()[STARTER]["pending"])
            finally:
                self.project.rmdir()
                original.rename(self.project)
            for changed in (dict(record, agent_home=str(self.root / "other-home")),
                            dict(record, model_server="local")):
                save(changed)
                self.call("act", pin=idle["pin"], id=1, error="target")
            save(record)
            request = self.propose_start(spec)
            review = request["review"]
            self.call("approve", **request, error="review")
            self.call("start", **request, error="consent")
            for change in (dict(folder=str(self.root)), dict(account="other"), dict(tag="other"),
                           dict(directory=dict(review["start"]["directory"], inode=1))):
                altered = dict(review, start=dict(review["start"], **change))
                self.call("start", pin=request["pin"], review=altered, error="review")
        with self.supervisor():
            fresh = self.starter_idle()
            self.assertEqual(fresh["pending"]["token"], review["token"])
            self.call("start", **request, error="stale")
            self.call("reject", pin=fresh["pin"])
            refused = self.starter_idle()
            self.assertEqual(refused["last"]["outcome"], "refused")
            self.assertEqual(refused["last"]["token"], review["token"])
            self.assertTrue(refused["last"]["start"])
            second = self.propose_start(spec)
            self.assertNotEqual(second["review"]["token"], review["token"])
            self.call("start", pin=second["pin"], review=review, error="review")
            revoked = self.call("revoke", pin=second["pin"])[STARTER]
            self.assertIsNone(revoked["pending"])
            self.call("start", **second, error="stale")
            self.call("start", pin=revoked["pin"], review=second["review"], error="revoked")
        with closing(sqlite3.connect(self.root / "state/resident-services-v1/services.sqlite3")) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM journal").fetchone()[0], 0)
        self.assertEqual((self.root / "argv.jsonl").read_bytes(), before)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_confirmed_blank_start(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, _ = self.prepare()
        self.assertTrue(Path(self.socket).is_socket())
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            review = request["review"]
            db = self.root / "state/resident-services-v1/services.sqlite3"
            generation = request["pin"]["generation"]
            with closing(sqlite3.connect(db)) as conn:
                pending = json.loads(conn.execute("SELECT body FROM services WHERE generation=?",
                                                  (generation,)).fetchone()[0])
            (self.root / "resident-fixture.json").write_bytes(
                encoded([target, review["token"], record["pid"]]))
            self.confirm("start", request)
            # Source availability can be idle before the off-actor worker
            # has reconciled the newly admitted launch.
            accepted = self.until(lambda s, _: s["status"] == "idle" and s["last"] is not None, STARTER)
            self.assertIsNone(accepted["pending"])
            self.assertEqual(accepted["last"]["token"], review["token"])
            self.assertEqual(accepted["last"]["outcome"], "accepted")
            self.assertTrue(accepted["last"]["start"])
            name = accepted["last"]["session"]
            self.assertEqual(name, f"codex/{self.project.name}/" + review["start"]["tag"])
            self.wait(lambda: self.binding(name).get("conversation_id"))
            new = self.binding(name)
            self.assertEqual(new["cwd"], str(self.project.resolve()))
            self.assertNotEqual(str(uuid.UUID(new["launch_id"])), review["token"])
            for key in ("run_id", "session_id", "conversation_id"):
                self.assertNotEqual(new[key], record[key])
            self.assertIsNone(accepted.get("follow"))
            self.assertEqual(accepted["target"], target)
            created = dict(name=name, sessionId=new["session_id"], runId=new["run_id"],
                           conversationId=new["conversation_id"])
            denied = dict(id=STARTER, sha256=spec["sha256"], target=target,
                          token=review["token"], created=created)
            self.call("follow", pin=accepted["pin"], review=denied, error="review")
            self.call("start", **request, error="stale")
        with self.supervisor():
            settled = self.starter_idle()
            self.assertEqual(settled["last"], accepted["last"])
            self.assertIsNone(settled.get("follow"))
            self.assertEqual(settled["target"], target)
            self.assertIsNone(settled["pending"])
            self.assertEqual(settled["page"]["actions"], [])
            self.assertEqual(self.binding(name)["run_id"], new["run_id"])
        # Reconstruct a crash after the helper ran but before the background
        # service wrote its receipt. Keep the actual launch ID and journal.
        with closing(sqlite3.connect(db)) as conn:
            saved, launch = json.loads(conn.execute("SELECT review FROM journal WHERE token=?",
                                                    (review["token"],)).fetchone()[0])
            self.assertEqual(saved, review)
            self.assertEqual(launch["id"], new["launch_id"])
            pending["pin"]["revision"] += 1
            pending["admitted"] = True
            # Preserve the canonical order checked by the store.
            admitted = {}
            for key, value in pending.items():
                admitted[key] = value
                if key == "admitted":
                    admitted["launch"] = launch
            conn.execute("UPDATE services SET body=? WHERE generation=?", (encoded(admitted), generation))
            conn.commit()
        self.assertTrue(self.call()[STARTER]["admitted"])
        with self.supervisor():
            recovered = self.starter_idle()
            self.assertEqual(recovered["last"], accepted["last"])
            self.assertEqual(self.binding(name)["run_id"], new["run_id"])
            self.assertIsNone(recovered["pending"])
        # A conflicting or lost reservation cannot be reconstructed just
        # from a matching name and a genuine native launch record.
        with closing(sqlite3.connect(db)) as conn:
            conn.execute("UPDATE services SET body=? WHERE generation=?", (encoded(admitted), generation))
            conn.execute("DELETE FROM journal WHERE token=?", (review["token"],))
            conn.commit()
        with self.supervisor():
            unknown = self.starter_idle()
            self.assertEqual(unknown["last"], dict(token=review["token"], start=True, outcome="unknown"))
            self.assertIsNone(unknown["pending"])
            self.assertFalse(self.call("revoke", pin=unknown["pin"])[STARTER]["enabled"])
        launches = [json.loads(line) for line in (self.root / "argv.jsonl").read_text().splitlines()]
        self.assertEqual([row["agent"] for row in launches], ["codex", "codex"])
        self.assertEqual(launches[0]["codex_home"], launches[1]["codex_home"])
        self.assertNotIn(review["text"], json.dumps(launches[1]["argv"]))
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_confirmed_follow_observes_only_the_created_run(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, save_source = self.prepare()
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        # Delay only the second scripted Codex. Its process can be bound
        # before it supplies an authoritative conversation ID.
        gate = self.root / "hold-conversation"
        gate.touch()
        script = (self.bin / "codex").read_text()
        self.assertIn("import tty\n", script)
        self.script("codex", script.replace("import tty\n", """import tty
deadline = time.monotonic() + 40
while (home / "hold-conversation").exists():
    if time.monotonic() >= deadline:
        sys.exit(1)
    time.sleep(0.05)
""", 1))
        with self.supervisor():
            request = self.propose_start(spec)
            token = request["review"]["token"]
            (self.root / "resident-fixture.json").write_bytes(encoded([target, token, record["pid"]]))
            try:
                self.confirm("start", request)
                waiting = self.until(lambda s, _: s.get("follow") == {"state": "waiting"}, STARTER)
                self.assertEqual(waiting["target"], target)
                self.assertEqual(waiting["last"]["outcome"], "accepted")
                self.assertTrue(waiting["last"]["start"])
                self.assertEqual(waiting["last"]["token"], token)
                name = waiting["last"]["session"]
                started = self.binding(name)
                self.assertFalse(started.get("conversation_id"))
            finally:
                gate.unlink()
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
            new = self.binding(name)
            created = dict(name=name, sessionId=started["session_id"], runId=started["run_id"],
                           conversationId=new["conversation_id"])
            self.assertTrue(created["conversationId"])
            self.assertEqual(ready["follow"], {"state": "ready", "target": created})
            self.assertEqual(ready["last"], waiting["last"])
            self.assertEqual(ready["target"], target)
            review = dict(id=STARTER, sha256=spec["sha256"], target=target, token=token, created=created)
            self.call("follow", pin=waiting["pin"], review=review, error="stale")
            for key in ("runId", "sessionId", "conversationId"):
                altered = dict(review, created={**created, key: str(uuid.uuid4())})
                self.call("follow", pin=ready["pin"], review=altered, error="review")
            self.call("follow", pin=ready["pin"], review=review, error="consent")
            self.assertEqual(self.call()[STARTER]["target"], target)
            # The source still drives observations until explicit confirmation.
            save_source(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, _: s["status"] == "busy", STARTER)
            self.assertEqual(busy["follow"], ready["follow"])
            self.assertEqual(busy["target"], target)
            self.call("follow", pin=ready["pin"], review=review, error="stale")
            self.confirm("follow", dict(pin=busy["pin"], review=review))
            self.call("follow", pin=busy["pin"], review=review, error="stale")

            def following(status):
                entry = self.until(lambda s, _: s["status"] == status, STARTER)
                self.assertEqual(entry["target"], created)
                self.assertEqual(entry["follow"], {"state": "active"})
                self.assertEqual(entry["last"], waiting["last"])
                self.assertIsNone(entry["pending"])
                for surface in (entry["page"], entry["tab"]):
                    self.assertEqual(surface["actions"], [])
                    self.assertEqual({row["label"]: row["value"] for row in surface["rows"]},
                                     {"Created session": status.title(), "Read-only": "Following"})
                return entry

            active = following("idle")
            self.call("act", pin=active["pin"], id=1, error="command")
        # The source remains busy across restart. Only the exact created
        # run may change either view, even when the session name survives.
        with self.supervisor():
            following("idle")
            state = self.root / "state"
            path = (state / "sessions" / (new["session_id"] + ".json") if new.get("layout") == "id"
                    else state / (hashlib.sha256(name.encode()).hexdigest() + ".json"))
            saved = json.loads(path.read_bytes())
            self.assertEqual(saved["run_id"], created["runId"])

            def publish(**changes):
                staging = path.with_suffix(".tmp-fixture")
                staging.write_bytes(encoded(dict(saved, **changes)))
                staging.chmod(0o600)
                staging.replace(path)

            try:
                publish(phase="working", activity="busy")
                following("busy")
                publish(run_id=str(uuid.uuid4()))
                following("offline")
            finally:
                publish()
                save_source(record)
            idle = following("idle")
            revoked = self.call("revoke", pin=idle["pin"])[STARTER]
            self.assertFalse(revoked["enabled"])
            self.call("follow", pin=revoked["pin"], review=review, error="revoked")
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 2)
        self.assertEqual(log.read_bytes(), b"")

    @unittest.skipUnless(TEST_BIN, "requires matching private Rust test binary")
    def test_recovered_creation_cannot_authorize_a_resumed_process(self):
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        _, record, target, log, _, _ = self.prepare()
        (self.bin / "hgs").symlink_to(HGS)
        spec = self.starter_spec(target)
        spec["grants"]["session.follow.review/1"] = True
        self.call("install", **spec)
        with self.supervisor():
            request = self.propose_start(spec)
            token = request["review"]["token"]
            (self.root / "resident-fixture.json").write_bytes(encoded([target, token, record["pid"]]))
            self.confirm("start", request)
            ready = self.until(lambda s, _: (s.get("follow") or {}).get("state") == "ready", STARTER)
        created = ready["follow"]["target"]
        new = self.binding(created["name"])
        state = self.root / "state"
        marker = json.loads((state / "launches" / (new["launch_id"] + ".json")).read_bytes())
        self.assertEqual(marker["initial_run_id"], created["runId"])
        self.assertEqual(marker["session_id"], created["sessionId"])
        path = (state / "sessions" / (created["sessionId"] + ".json") if new.get("layout") == "id"
                else state / (hashlib.sha256(created["name"].encode()).hexdigest() + ".json"))
        saved = json.loads(path.read_bytes())
        staging = path.with_suffix(".tmp-fixture")

        def publish(value):
            staging.write_bytes(encoded(value))
            staging.chmod(0o600)
            staging.replace(path)

        # A resume carries forward launch, session, name and conversation.
        # The new process cannot receive an old offer after a service restart.
        try:
            publish(dict(saved, run_id=str(uuid.uuid4()), startup_kind="resume",
                         expected_id=created["conversationId"]))
            with self.supervisor():
                current = self.starter_idle()
                self.assertNotIn("follow", current)
                self.assertEqual(current["target"], target)
                self.assertEqual(current["last"], ready["last"])
                self.call("follow", pin=current["pin"], review=dict(
                    id=STARTER, sha256=spec["sha256"], target=target, token=token,
                    created=created), error="review")
        finally:
            publish(saved)
        self.assertEqual(log.read_bytes(), b"")

    def test_trial(self):
        before = digest(HGS)
        self.env["XDG_RUNTIME_DIR"] = str(self.root)
        name, record, target, log, path, save = self.prepare()
        self.assertEqual(self.call(), {})
        db = self.root / "state/resident-services-v1/services.sqlite3"
        self.assertFalse(db.exists())
        shift = self.root / "shift.wasm"
        subprocess.run(["sh", test_pause.REPO / "examples/shift-service/build.sh", shift],
                       check=True, env=self.env, cwd=self.root, timeout=20)
        spec = dict(id="shift.desk", module=str(shift), sha256=digest(shift), target=target,
                    grants={"session.observe/1": True, "session.send.review/1": True})
        self.call("install", error="digest", **dict(spec, sha256="0" * 64))
        self.call("install", error="target", **dict(spec, target=dict(target, runId=str(uuid.uuid4()))))
        self.assertFalse(db.exists())
        first = self.call("install", **spec)["shift.desk"]
        self.assertEqual(first["status"], "paused")
        self.call("act", pin=first["pin"], id=1)
        self.call("act", pin=first["pin"], id=1, error="stale")
        pulse = os.environ.get("ZERUS_PULSE_WASM")
        if pulse:
            self.call("install", id="example.pulse", module=pulse, sha256=digest(Path(pulse)),
                      target=target, grants={"session.observe/1": True, "session.send.review/1": False})
        with self.supervisor():
            self.until(lambda s, p: s["status"] == "idle" and (not p or p["status"] == "idle"))
            save(dict(record, phase="working", activity="busy"))
            self.until(lambda s, p: s["status"] == "busy" and (not p or p["status"] == "busy"))
            save(record)
            idle = self.until(lambda s, p: s["status"] == "idle" and (not p or p["status"] == "idle"))
            self.call("act", pin=idle["pin"], id=2)
            waiting = self.until(lambda s, p: s["pending"])
            self.assertEqual(waiting["pending"]["text"], "Please review the shift brief.")
            review = dict(id=spec["id"], target=target, sha256=spec["sha256"], **waiting["pending"])
            self.call("approve", pin=waiting["pin"], review=dict(review, text="Changed"), error="review")
            self.call("approve", pin=waiting["pin"], review=review, error="consent")
            with closing(sqlite3.connect(db)) as conn:
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM journal").fetchone()[0], 0)
            capture = os.environ.get("ZERUS_RESIDENT_CAPTURE")
            if capture:
                with open(capture, "x") as f:
                    json.dump(dict(entries=list(self.call().values())), f)
        self.assertEqual(self.call()["shift.desk"]["status"], "paused")
        self.call("approve", pin=waiting["pin"], review=review, error="review")
        with self.supervisor():
            fresh = self.until(lambda s, p: s["pin"] != waiting["pin"] and (
                not p or int(p["page"]["rows"][-1]["value"]) >= 1))
            self.assertEqual(fresh["pending"], waiting["pending"])
            self.call("approve", pin=waiting["pin"], review=review, error="stale")
            save(dict(record, phase="working", activity="busy"))
            busy = self.until(lambda s, p: s["status"] == "busy")
            self.call("approve", pin=busy["pin"], review=review, error="review")
            self.call("reject", pin=busy["pin"])
            rejected = self.until(lambda s, p: s["last"] and s["tab"]["rows"][0]["value"] == "Busy")
            self.assertEqual(rejected["last"]["outcome"], "refused")
            self.call("act", pin=rejected["pin"], id=3)
            save(record)
            retry = self.until(lambda s, p: s["pending"])
            self.assertNotEqual(retry["pending"]["token"], waiting["pending"]["token"])
            self.assertEqual(retry["page"]["rows"][-1]["value"], "Refused")
            save(dict(record, run_id=str(uuid.uuid4())))
            offline = self.until(lambda s, p: s["status"] == "offline")
            self.call("revoke", pin=offline["pin"])
            self.call("retire", pin=self.call()["shift.desk"]["pin"])
            save(record)
        self.assertNotIn("shift.desk", self.call())
        new = self.call("install", **spec)["shift.desk"]
        self.assertNotEqual(first["pin"]["generation"], new["pin"]["generation"])
        self.call("act", pin=first["pin"], id=1, error="stale")
        # Reconstruct the two durable interruption points in this disposable
        # registry. The original CLI is gone. Recovery has no send authority.
        for accepted in (False, True):
            with self.supervisor():
                pending = self.until(lambda s, p: s["pending"])
            token = pending["pending"]["token"]
            generation = pending["pin"]["generation"]
            review = dict(id=spec["id"], sha256=spec["sha256"], target=target,
                          token=token, text=pending["pending"]["text"])
            with closing(sqlite3.connect(db)) as conn:
                body = json.loads(conn.execute("SELECT body FROM services WHERE generation=?",
                                               (generation,)).fetchone()[0])
                self.assertEqual(body["pending"], pending["pending"])
                body["admitted"] = True
                body["pin"]["revision"] += 1
                conn.execute("UPDATE services SET body=? WHERE generation=?",
                             (encoded(body), generation))
                conn.execute("INSERT INTO journal(token,generation,review,accepted) VALUES(?,?,?,?)",
                             (token, generation, encoded(review), int(accepted)))
                conn.commit()
            with self.supervisor():
                result = self.until(lambda s, p: s["last"] and s["status"] == "idle")
                self.assertEqual(result["last"], {"token": token,
                                                "outcome": "accepted" if accepted else "unknown"})
                self.assertIsNone(result["pending"])
                self.assertFalse(result["admitted"])
                self.assertEqual(log.read_bytes(), b"")
            self.call("revoke", pin=result["pin"])
            self.call("retire", pin=self.call()["shift.desk"]["pin"])
            if not accepted:
                self.call("install", **spec)
        self.assertEqual(log.read_bytes(), b"")
        self.assertEqual(digest(HGS), before)
        print("Verified host", before, "Shift", spec["sha256"], "Pulse", digest(Path(pulse)) if pulse else "omitted")


if __name__ == "__main__":
    unittest.main()
