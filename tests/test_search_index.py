#!/usr/bin/env python3
"""Private on-demand index protocol; no agents, desktop, services or live data."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

REPO = Path(__file__).resolve().parents[1]
HGS = Path(os.environ.get("HGS_TEST_BIN", REPO / "target/debug/hgs")).resolve()


class SearchIndex(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="hgs-index-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.state = self.root / "state"
        self.state.mkdir(mode=0o700)
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("HGS_", "ZERUS_CLIENT_")) and key not in ("TMUX", "TMUX_PANE")}
        self.env.update(HOME=str(self.root), HGS_STATE_DIR=str(self.state),
                        HGS_CONFIG_DIR=str(self.root / "config"), HGS_SELF="fixture", HGS_PEERS="")
        if os.name == "nt":
            # The existing override admits __state for an isolated state only;
            # this suite never installs or starts a session host.
            self.env.update(USERPROFILE=str(self.root), HGS_HOST_ALLOW_UNSTAGED="1")

    def invoke(self, flag, request=None, check=True):
        flags = flag if isinstance(flag, list) else [flag]
        result = subprocess.run([str(HGS), "__state", "search", *flags], env=self.env,
                                input=json.dumps(request) if request is not None else "",
                                text=True, encoding="utf-8", capture_output=True, timeout=5)
        if check:
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(result.stdout)
        return result

    def fixture(self):
        identity = dict(name="codex/example/search", run_id=str(uuid.uuid4()),
                        conversation_id=str(uuid.uuid4()), archive_id="")
        transcript = self.root / (identity["conversation_id"] + ".jsonl")
        event = dict(type="event_msg", timestamp=42,
                     payload=dict(type="agent_message", id="public-one", message="needle public response"))
        transcript.write_text(json.dumps(event) + "\n")
        binding = self.state / (hashlib.sha256(identity["name"].encode()).hexdigest() + ".json")
        binding.write_text(json.dumps({**identity, "version": 1, "agent": "codex",
                                       "transcript": str(transcript), "cwd": str(self.state)}))
        return identity, binding, transcript

    def test_cold_status_does_not_create_an_index(self):
        before = list(self.state.iterdir())
        reply = self.invoke("--index-status")
        self.assertEqual(reply["coverage"]["state"], "cold")
        self.assertEqual(list(self.state.iterdir()), before)

    def test_a_packed_legacy_index_upgrades_in_place_and_remains_readable_during_a_write(self):
        identity, binding, transcript = self.fixture()
        original = (binding.read_bytes(), transcript.read_bytes())
        self.invoke("--index-step", dict(abi="content-search-index-v1", targets=[identity]))
        path = self.state / "content-search-v1/index.sqlite3"
        with closing(sqlite3.connect(path)) as db:
            db.execute("DROP TABLE activity_heads")
            db.execute("DELETE FROM meta WHERE key='capacity_replay'")
            db.execute("CREATE TABLE padding(n INTEGER PRIMARY KEY, payload BLOB)")
            token = db.execute("SELECT value FROM meta WHERE key='identity'").fetchone()
            page_size = db.execute("PRAGMA page_size").fetchone()[0]
            pages = (64 << 20) // page_size
            db.execute(f"PRAGMA max_page_count={pages}")
            # One large overflow chain, then individual half-page rows until
            # every page of the old hard limit is occupied.
            for _ in range(32):
                available = (pages - db.execute("PRAGMA page_count").fetchone()[0]
                             + db.execute("PRAGMA freelist_count").fetchone()[0])
                if available == 0:
                    break
                size = max(0, available - 4) * (page_size - 4) + page_size * 3 // 5
                db.execute("INSERT INTO padding(payload) VALUES(zeroblob(?))", (size,))
            db.commit()
            self.assertEqual(db.execute("PRAGMA freelist_count").fetchone(), (0,))
            self.assertEqual(path.stat().st_size, 64 << 20)
        status = self.invoke("--index-status")["coverage"]
        self.assertEqual(status["messages"], 1)
        self.assertGreater(status["file_cap_bytes"], status["file_bytes"])
        with closing(sqlite3.connect(path)) as db:
            self.assertEqual(db.execute("SELECT value FROM meta WHERE key='identity'").fetchone(), token)
            self.assertIsNone(db.execute("SELECT 1 FROM activity_heads LIMIT 1").fetchone())
            db.execute("BEGIN IMMEDIATE")
            self.assertEqual(self.invoke("--index-status")["coverage"]["messages"], 1)
            db.rollback()
        self.assertEqual((binding.read_bytes(), transcript.read_bytes()), original)

    def test_foreground_status_can_wait_out_a_short_exclusive_writer(self):
        self.invoke("--index-discover")
        path = self.state / "content-search-v1/index.sqlite3"
        with closing(sqlite3.connect(path)) as db:
            db.execute("BEGIN EXCLUSIVE")
            with subprocess.Popen([str(HGS), "__state", "search", "--index-status"],
                                  env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  stdin=subprocess.DEVNULL, text=True) as reader:
                time.sleep(0.15)
                db.rollback()
                stdout, stderr = reader.communicate(timeout=5)
        self.assertEqual(reader.returncode, 0, stderr)
        self.assertEqual(json.loads(stdout)["coverage"]["messages"], 0)

    def test_step_uses_exact_target_and_preserves_authoritative_files(self):
        identity, binding, transcript = self.fixture()
        before = binding.read_bytes(), transcript.read_bytes()
        reply = self.invoke("--index-step", dict(abi="content-search-index-v1", targets=[identity]))
        self.assertEqual(reply["abi"], "content-search-index-v1")
        self.assertEqual(reply["progress"]["targets"], 1)
        self.assertLessEqual(reply["progress"]["records"], 128)
        self.assertLessEqual(reply["progress"]["bytes"], 4 << 20)
        self.assertEqual(reply["status"]["coverage"]["messages"], 1)
        self.assertEqual((binding.read_bytes(), transcript.read_bytes()), before)
        index = self.state / "content-search-v1" / "index.sqlite3"
        if os.name != "nt":
            self.assertEqual(index.stat().st_mode & 0o777, 0o600)
            self.assertEqual(index.parent.stat().st_mode & 0o777, 0o700)
        # The next pass catches a forgotten source even when it is not requested.
        binding.unlink()
        self.invoke("--index-step", dict(abi="content-search-index-v1", targets=[]))
        with closing(sqlite3.connect(index)) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM messages").fetchone()[0], 0)
            self.assertEqual(db.execute("SELECT SUM(active) FROM sources").fetchone()[0], 0)

    def test_protocol_rejects_wrong_abi_and_unbounded_target_lists(self):
        identity, _, _ = self.fixture()
        for request in [dict(abi="unknown", targets=[identity]),
                        dict(abi="content-search-index-v1", targets=[identity] * 17),
                        dict(abi="content-search-index-v1", targets=[{**identity, "extra": "rejected"}])]:
            self.assertNotEqual(self.invoke("--index-step", request, check=False).returncode, 0)

    def test_text_on_both_sides_of_large_images_survives_resume_and_old_gap_repair(self):
        identity, _, transcript = self.fixture()
        request = dict(abi="content-search-index-v1", targets=[identity])
        secret = "PicturePayloadMarker"
        data = "data:image/png;base64," + secret + ("A" * ((3 << 20) + 71))
        content = [dict(type="input_text", text="beforeimage"),
                   dict(type="input_image", image_url=data, path="/hidden/drawing.png"),
                   dict(type="input_text", text="betweenimages"),
                   dict(type="input_image", image_url=data, filename="chart.png"),
                   dict(type="input_text", text="afterimage")]
        row = dict(type="response_item", timestamp=42,
                   payload=dict(type="message", role="user", id="with-images", content=content))
        tail = transcript.read_bytes()
        transcript.write_bytes(json.dumps(row).encode() + b"\n" + tail)
        path = self.state / "content-search-v1/index.sqlite3"
        self.invoke("--index-discover")
        for _ in range(16):
            step = self.invoke("--index-step", request)
            self.assertLessEqual(step["progress"]["bytes"], 4 << 20)
            with closing(sqlite3.connect(path)) as db:
                cursor = db.execute("SELECT cursor FROM input_cursors").fetchone()[0]
                self.assertNotIn(secret, cursor)
                self.assertNotIn("beforeimage", cursor)
            if step["status"]["coverage"]["messages"] == 2:
                break
        else:
            self.fail("Media projection failed to advance")
        self.assertEqual(step["status"]["coverage"]["unavailable_sources"], 0)
        with closing(sqlite3.connect(path)) as db:
            body = db.execute("SELECT body FROM messages WHERE message='with-images'").fetchone()[0]
            for label in ["beforeimage", "betweenimages", "afterimage", "drawing.png", "chart.png"]:
                self.assertIn(label, body)
            for hidden in [secret, "data:image", "/hidden"]:
                self.assertNotIn(hidden, body)
            # Simulate the old reader finishing with an image gap. Its
            # original head and tail must still be verified before rewind.
            db.execute("DELETE FROM meta WHERE key='text_replay_v1'")
            db.execute("UPDATE input_cursors SET cursor=json_set(cursor,'$.incomplete',json('true'))")
            db.execute("UPDATE sources SET complete=0,unavailable=1")
            db.execute("UPDATE catalog_queue SET done=1")
            db.commit()
        self.assertTrue(self.invoke("--index-status")["catalog"]["replay_pending"])
        subprocess.run([str(HGS), "__state", "content-search-worker"], env=self.env,
                       capture_output=True, check=True, timeout=20)
        status = self.invoke("--index-status")
        self.assertEqual(status["coverage"]["unavailable_sources"], 0)
        self.assertEqual(status["coverage"]["messages"], 2)
        self.assertFalse(status["catalog"]["replay_pending"])
        for flags in [[], ["--indexed", "--index-preview"]]:
            for query in ["beforeimage", "afterimage", "chart.png", secret]:
                hits = self.invoke(["--query", query, *flags])["results"]
                self.assertEqual([r["message_id"] for r in hits], [] if query == secret else ["with-images"])

    def test_missing_and_partial_are_counted_separately_and_clear_on_recovery(self):
        identity, _, transcript = self.fixture()
        request = dict(abi="content-search-index-v1", targets=[identity])
        original = transcript.read_bytes()
        transcript.unlink()
        def step():
            return self.invoke("--index-step", request)["status"]["coverage"]
        missing = step()
        self.assertEqual((missing["partial_sources"], missing["missing_sources"]), (0, 1))
        transcript.write_bytes(b"malformed\n" + original)
        partial = step()
        self.assertEqual((partial["partial_sources"], partial["missing_sources"]), (1, 0))
        self.assertEqual(partial["messages"], 1)
        self.assertEqual(step()["partial_sources"], 1)
        transcript.unlink()
        self.assertEqual(step()["missing_sources"], 1)
        self.assertEqual(step()["partial_sources"], 0)

    def test_inline_payload_never_reaches_public_text_or_index(self):
        identity, binding, transcript = self.fixture()
        marker = "PicturePayloadMarker"
        message = f"leftword data:image/png;base64,{marker} rightword"
        row = dict(type="event_msg", timestamp=42,
                   payload=dict(type="agent_message", id="with-inline", message=message))
        transcript.write_text(json.dumps(row) + "\n")
        binding.write_text(json.dumps({**json.loads(binding.read_text()), "prompt": message, "turn_started": 85}))
        self.invoke("--index-step", dict(abi="content-search-index-v1", targets=[identity]))
        with closing(sqlite3.connect(self.state / "content-search-v1/index.sqlite3")) as db:
            bodies = db.execute("SELECT body FROM messages").fetchall()
            self.assertTrue(bodies)
            for body, in bodies:
                self.assertNotIn(marker, body)
                self.assertIn("leftword", body)
                self.assertIn("rightword", body)
        self.assertFalse(self.invoke(["--query", marker])["results"])

    def test_worker_keeps_reading_and_recovers_old_done_rows_after_oversized_records(self):
        _, _, transcript = self.fixture()
        head = transcript.read_bytes()
        huge = json.dumps(dict(type="response_item", payload=dict(
            type="function_call_output", output="x" * ((4 << 20) + 32)))).encode()
        tail = head.replace(b"public-one", b"public-two").replace(b"needle public", b"following")
        transcript.write_bytes(head + huge + b"\n" + tail)
        path = self.state / "content-search-v1/index.sqlite3"

        def run_worker():
            subprocess.run([str(HGS), "__state", "content-search-worker"], env=self.env,
                           capture_output=True, check=True, timeout=15)
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(db.execute("SELECT done FROM catalog_queue").fetchall(), [(1,)])
                cursor = json.loads(db.execute("SELECT cursor FROM input_cursors").fetchone()[0])
                self.assertEqual(cursor["offset"], transcript.stat().st_size)
                self.assertFalse(cursor["skipping"])
                self.assertTrue(cursor["incomplete"])
                self.assertEqual(db.execute("SELECT count(*) FROM messages WHERE body LIKE '%following%'").fetchone()[0], 1)

        for _ in range(10):
            self.invoke("--index-catchup")
            with closing(sqlite3.connect(path)) as db:
                row = db.execute("SELECT cursor FROM input_cursors").fetchone()
                if row and json.loads(row[0])["skipping"]:
                    interrupted = row[0]
                    break
        else:
            self.fail("Worker never reached the oversized line")
        run_worker()
        # Simulate the old queue completing a source after its first skipped
        # block. Preserve its real file identity and verification samples.
        with closing(sqlite3.connect(path)) as db:
            db.execute("DELETE FROM meta WHERE key='tail_repair_v1'")
            db.execute("UPDATE input_cursors SET cursor=?", [interrupted])
            db.commit()
        self.assertTrue(self.invoke("--index-status")["catalog"]["replay_pending"])
        run_worker()
        self.assertFalse(self.invoke("--index-status")["catalog"]["replay_pending"])

    def test_context_surrounds_an_old_reply_in_both_progressive_reads(self):
        _, _, transcript = self.fixture()
        def event(i, kind, text):
            return json.dumps(dict(type="event_msg", timestamp=1793000000.123 + i,
                                   payload=dict(type=kind, message=text))) + "\n"
        transcript.write_text("".join([
            event(0, "agent_message", "first"),
            event(1, "user_message", "what happened?"),
            event(2, "agent_message", "needle"),
            event(3, "user_message", "please continue"),
            event(4, "agent_message", "done"),
            *(event(i, "agent_message", f"later {i}") for i in range(5, 200)),
        ]))
        self.warm_source(messages=200)
        flags = ["--indexed", "--query", "needle", "--scope", '{"filter":"reply"}', "--limit", "1"]
        self.assertNotIn("context", self.invoke(flags + ["--index-preview"])["results"][0])
        for phase in ["--index-preview", "--index-supplement"]:
            hits = self.invoke(flags + ["--context", phase])["results"]
            self.assertEqual(len(hits), 1)
            self.assertEqual(hits[0]["content"], "needle")
            context = hits[0]["context"]
            self.assertEqual([r["text"] for r in context["before"]], ["first", "what happened?"])
            self.assertEqual([r["text"] for r in context["after"]], ["please continue", "done"])
            self.assertEqual(set(context["before"][0]), {"mine", "at", "text"})

    def test_preview_uses_verified_hits_without_waiting_for_a_worker_or_scanning(self):
        _, _, transcript = self.fixture()
        self.warm_source()
        flags = ["--indexed", "--query", "needle", "--scope", '{"filter":"chat"}']
        first = self.invoke(flags + ["--index-preview"])
        self.assertTrue(first["results"])
        self.assertTrue(first["supplement"])
        self.assertIsNone(first["fallback"])
        self.assertFalse((self.state / "content-search-v1/worker-attempt.json").exists())
        with transcript.open("ab") as out:
            out.write(transcript.read_bytes().replace(b"public-one", b"public-two").replace(b"response", b"new response"))
        supplement = self.invoke(flags + ["--index-supplement"])
        self.assertEqual(len(supplement["results"]), 2)
        self.assertNotEqual(self.invoke(["--query", "needle", "--index-preview"], check=False).returncode, 0)
        self.assertNotEqual(self.invoke(flags + ["--cursor", "c", "--index-preview"], check=False).returncode, 0)

    def test_short_rows_stop_prefetch_and_oversized_rows_keep_the_next_message(self):
        identity, _, transcript = self.fixture()
        request = dict(abi="content-search-index-v1", targets=[identity])
        first = transcript.read_bytes()
        prefix = first + b"{}\n" * 127
        # A partial line at the read cap must not be interpreted as a message.
        transcript.write_bytes(prefix + b"x" * ((2 << 20) + 10) + b"\n"
                               + first.replace(b"public-one", b"public-two"))
        index = self.state / "content-search-v1/index.sqlite3"
        for _ in range(16):
            step = self.invoke("--index-step", request)
            self.assertLessEqual(step["progress"]["bytes"], 4 << 20)
            self.assertLessEqual(step["progress"]["records"], 128)
            if step["status"]["coverage"]["messages"] == 2:
                break
            if step["progress"]["records"] == 128:
                self.assertLess(step["progress"]["bytes"], 64 << 10)
        else:
            self.fail("Search did not resume after the oversized line")
        with closing(sqlite3.connect(index)) as db:
            self.assertEqual(db.execute("SELECT message FROM messages ORDER BY id").fetchall(),
                             [("public-one",), ("public-two",)])
            cursor = json.loads(db.execute("SELECT cursor FROM input_cursors").fetchone()[0])
            self.assertEqual(cursor["offset"], transcript.stat().st_size)
            self.assertFalse(cursor["skipping"])
            self.assertTrue(cursor["incomplete"])

    def test_catchup_is_bounded_and_reports_live_fallback(self):
        self.fixture()
        # Each pass is bounded in wall clock, discovery included: on a loaded
        # machine the process can be descheduled past the discovery budget and
        # stage nothing, so one pass may legitimately visit no path at all
        # (zerus-naq2m). Retry within a bound exactly as warm_source does, and
        # keep every pass inside the production budgets rather than relaxing
        # them; only the pass that visits the fixture reports live fallback.
        for _ in range(12):
            reply = self.invoke("--index-catchup")
            progress = reply["catchup"]
            self.assertLessEqual(progress["ingestion"]["records"], 128)
            self.assertLessEqual(progress["ingestion"]["bytes"], 4 << 20)
            if progress["visited_paths"]:
                break
        else:
            self.fail("catch-up did not visit the fixture path within 12 bounded passes: "
                      + json.dumps(reply))
        self.assertEqual(progress["visited_paths"], 1)
        self.assertEqual(reply["status"]["catalog"]["fallback_sources"], 1)
        self.assertNotEqual(reply["status"]["coverage"]["state"], "ready")

    def indexed(self, query="needle", limit=2, cursor=None, check=True):
        args = ["--indexed", "--query", query, "--limit", str(limit)]
        if cursor is not None:
            args += ["--cursor", cursor]
        return self.invoke(args, check=check)

    def archive_fixture(self):
        identity, binding, transcript = self.fixture()
        record = json.loads(binding.read_text())
        archive_id = str(uuid.uuid4())
        record.update(archive_id=archive_id, archived_at=42)
        archives = self.state / "archives"
        archives.mkdir()
        archived = archives / (archive_id + ".json")
        archived.write_text(json.dumps(record))
        binding.unlink()
        return identity, archived, transcript

    def warm_source(self, messages=1):
        # Warm-query contracts require a caught-up source. Each subprocess keeps
        # the production budgets; slow disks resume the persisted cursor.
        for _ in range(12):
            reply = self.invoke("--index-catchup")
            coverage = reply["status"]["coverage"]
            if coverage["messages"] == messages and coverage["pending_sources"] == 0:
                return
        self.fail("source did not catch up within 12 bounded passes: " + json.dumps(reply))

    def test_filters_precede_limits_on_fresh_and_indexed_paths_and_bind_cursors(self):
        identity, archive, transcript = self.archive_fixture()
        identity["archive_id"] = archive.stem
        events = [dict(type="event_msg", timestamp=i+1, payload=dict(type=kind, id=f"m{i}", message=body))
                  for i, (kind, body) in enumerate([
                      ("user_message", "needle from me"),
                      ("agent_message", "needle answer"),
                      ("user_message", '<zerus-message from="peer">needle question</zerus-message>'),
                  ])]
        transcript.write_text("".join(json.dumps(event) + "\n" for event in events))
        with closing(sqlite3.connect(self.state / "events.sqlite3")) as db, db:
            db.executescript("""
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
            """)
            for i in range(110):
                event = dict(type="PreToolUse" if i == 0 else "PostToolUse", tool="Read",
                             detail=f"needle result {i}", at=i+10, message_id=f"result-{i}")
                db.execute("INSERT INTO events VALUES(?,?,?,?)",
                           (i+1, identity["name"], identity["conversation_id"], json.dumps(event)))
        self.warm_source(messages=113)
        self.hold_worker_launch(self.state / "content-search-v1/index.sqlite3")

        def args(source, target=identity):
            return ["--indexed", "--query", "needle", "--limit", "1",
                    "--scope", json.dumps(dict(filter=source, target=target))]

        for category, expected in (("chat", "m1"), ("mine", "m0"), ("reply", "m1"),
                                   ("peer", "m2"), ("tool", "result-0"), ("output", "result-109")):
            reply = self.invoke(args(category))
            for channel in (reply, reply["fallback"]):
                self.assertEqual([r["message_id"] for r in channel["results"]], [expected], category)
                self.assertEqual(channel["results"][0]["category"], "reply" if category == "chat" else category)
        cursor = reply["next_cursor"]
        self.assertTrue(cursor)
        self.assertNotEqual(self.invoke(args("mine") + ["--cursor", cursor], check=False).returncode, 0)
        self.assertEqual(self.invoke(args("output") + ["--cursor", cursor])["results"][0]["message_id"],
                         "result-108")
        stale = self.invoke(args("all", dict(identity, run_id=str(uuid.uuid4()))))
        self.assertFalse(stale["results"])
        self.assertFalse(stale["fallback"]["results"])
        self.assertFalse(stale["fallback"]["discovery"]["complete"])
        self.assertNotEqual(self.invoke(args("invalid"), check=False).returncode, 0)

    def test_progress_does_not_infer_work_from_a_stale_report(self):
        self.fixture()
        self.warm_source()
        report = self.state / "content-search-v1/worker.json"
        if os.name == "nt":
            # An elevated Python process may default to Administrators.
            # Seed the file with the real writer, then simulate stale contents
            # in place without replacing its verified user ownership.
            subprocess.run([str(HGS), "__state", "content-search-worker"], env=self.env,
                           capture_output=True, check=True, timeout=15)
            self.assertTrue(report.is_file())
        report.write_text(json.dumps(dict(state="running", started=10, error="never publish this")))
        report.chmod(0o600)
        status = self.invoke("--index-status")
        self.assertEqual(status["progress"]["state"], "paused")
        self.assertNotIn("never publish", json.dumps(status))
        self.assertIsNone(status["progress"]["elapsed_seconds"])
        self.assertIn(self.invoke("--index-resume")["progress"]["state"], ["starting", "running", "complete"])
        for _ in range(60):
            time.sleep(.05)
            if self.invoke("--index-status")["progress"]["state"] == "complete":
                break
        else:
            self.fail("resumed worker did not drain its fixture")

    def test_indexed_archive_pages_use_exact_targets_and_reject_mismatched_cursors(self):
        identity, archived, transcript = self.archive_fixture()
        events = [dict(type="event_msg", timestamp=i, payload=dict(type="agent_message",
                  id="message-" + str(i), message="needle response " + str(i))) for i in range(1, 5)]
        transcript.write_text("".join(json.dumps(event) + "\n" for event in events))
        self.warm_source(messages=4)
        # A first-page read may legally yield at its unchanged work budget.
        # Continue only that state; unavailable replies must still fail below.
        for _ in range(12):
            reply = self.indexed()
            if reply["index_coverage"]["state"] != "indexing":
                break
        self.assertEqual(reply["abi"], "content-search-query-v1")
        self.assertEqual(reply["index_coverage"]["state"], "ready")
        self.assertIsNone(reply["fallback"])
        self.assertEqual([r["message_id"] for r in reply["results"]], ["message-4", "message-3"])
        target = reply["results"][0]
        self.assertEqual(target["run_id"], identity["run_id"])
        self.assertEqual(target["session"]["archive_id"], archived.stem)
        second = self.indexed(cursor=reply["next_cursor"])
        self.assertEqual([r["message_id"] for r in second["results"]], ["message-2", "message-1"])
        self.assertIsNone(second["next_cursor"])
        self.assertNotEqual(self.indexed(query="other", cursor=reply["next_cursor"], check=False).returncode, 0)
        # A forgotten target cannot leak through a continuation between passes.
        archived.unlink()
        forgotten = self.indexed(cursor=reply["next_cursor"])
        self.assertEqual(forgotten["results"], [])

    def test_indexed_live_queries_keep_the_current_bounded_scan_and_new_messages(self):
        _, _, transcript = self.fixture()
        self.warm_source()
        self.hold_worker_launch(self.state / "content-search-v1/index.sqlite3")
        first = self.indexed()
        self.assertEqual(first["results"][0]["message_id"], "public-one")
        self.assertIsNotNone(first["fallback"])
        self.assertEqual(first["fallback"]["results"][0]["message_id"], "public-one")
        with transcript.open("a") as stream:
            stream.write(json.dumps(dict(type="event_msg", timestamp=43,
                         payload=dict(type="agent_message", id="new-turn", message="needle new turn"))) + "\n")
        second = self.indexed()
        self.assertEqual(second["fallback"]["results"][0]["message_id"], "new-turn")
        self.assertEqual([r["message_id"] for r in second["results"]], ["public-one"])
        self.assertEqual(second["unavailable_sessions"], 0)
        self.assertEqual(second["catalog"]["pending_paths"], 1)
        self.warm_source(messages=2)
        third = self.indexed()
        self.assertEqual(third["results"][0]["message_id"], "new-turn")
        self.assertEqual(third["fallback"]["results"][0]["message_id"], "new-turn")

    def test_several_worker_slices_of_growth_preserve_earlier_hits(self):
        _, _, transcript = self.fixture()
        self.warm_source()
        self.hold_worker_launch(self.state / "content-search-v1/index.sqlite3")
        # A burst of metadata followed by a public reply between two searches.
        noise = json.dumps(dict(type="response_item", payload=dict(
            type="function_call_output", output="x" * 2420))) + "\n"
        with transcript.open("a") as out:
            out.write(noise * 305)
            out.write(json.dumps(dict(type="event_msg", timestamp=43,
                      payload=dict(type="agent_message", id="new-turn", message="needle new turn"))) + "\n")
        pending = self.indexed()
        self.assertEqual([r["message_id"] for r in pending["results"]], ["public-one"])
        self.assertEqual(pending["fallback"]["results"][0]["message_id"], "new-turn")
        self.assertEqual(pending["proof"]["records"], 306)
        self.assertLessEqual(pending["proof"]["bytes"], 8 << 20)
        self.assertEqual(pending["unavailable_sessions"], 0)
        self.assertEqual(pending["catalog"]["pending_paths"], 1)

    def test_claude_growth_keeps_older_hits_until_a_foreign_session_marker(self):
        identity, binding, transcript = self.fixture()
        name = "claude/example/search"
        target = self.state / (hashlib.sha256(name.encode()).hexdigest() + ".json")
        target.write_text(json.dumps({**json.loads(binding.read_text()), "name": name, "agent": "claude"}))
        binding.unlink()

        def append(session, number):
            event = dict(sessionId=session, uuid=f"m{number}", type="assistant", timestamp=number,
                         message=dict(role="assistant", content=f"needle reply {number}"))
            with transcript.open("a") as out:
                out.write(json.dumps(event) + "\n")

        transcript.write_text("")
        append(identity["conversation_id"], 1)
        self.warm_source()
        self.hold_worker_launch(self.state / "content-search-v1/index.sqlite3")
        append(identity["conversation_id"], 2)
        growing = self.indexed()
        self.assertEqual([r["message_id"] for r in growing["results"]], ["m1"])
        self.assertEqual([r["message_id"] for r in growing["fallback"]["results"]], ["m2", "m1"])
        append(str(uuid.uuid4()), 3)
        changed = self.indexed()
        for channel in (changed, changed["fallback"]):
            self.assertEqual(channel["results"], [])
            self.assertEqual(channel["unavailable_sessions"], 1)

    @unittest.skipUnless(sys.platform in ("linux", "darwin"), "Activity rollback journal reuse")
    def test_archive_preview_requests_late_activity_without_rewalking_bindings(self):
        identity, _, _ = self.archive_fixture()
        with closing(sqlite3.connect(self.state / "events.sqlite3")) as db:
            db.executescript("""
                PRAGMA journal_mode=TRUNCATE;
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
            """)

            def append(message):
                event = dict(type="Stop", detail=message, message_id=message, at=42)
                with db:
                    db.execute("INSERT INTO events(name,conversation,payload) VALUES(?,?,?)",
                               (identity["name"], identity["conversation_id"], json.dumps(event)))

            append("earlier")
            self.warm_source(messages=2)
            self.hold_worker_launch(self.state / "content-search-v1/index.sqlite3")
            flags = ["--indexed", "--query", "latearrival"]
            self.assertFalse(self.invoke(flags + ["--index-preview"]).get("supplement"))
            append("latearrival")
            discovery = self.invoke("--index-discover")["discovery"]
            self.assertTrue(discovery["complete"])
            self.assertEqual(discovery["entries"], 0)
            self.assertTrue(self.invoke(flags + ["--index-preview"])["supplement"])
            fresh = self.invoke(flags + ["--index-supplement"])
            self.assertEqual([row["message_id"] for row in fresh["results"]], ["latearrival"])

    def test_activity_pages_keep_exact_prior_conversations_and_reject_retired_rows(self):
        identity, archive, transcript = self.archive_fixture()
        transcript.write_text("")
        record = json.loads(archive.read_text())
        record.update(journal_name="codex/example/original", cleared_conversations=["previous"])
        archive.write_text(json.dumps(record))
        journal = self.state / "events.sqlite3"
        with closing(sqlite3.connect(journal)) as db, db:
            db.executescript("""
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
                WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<50000)
                INSERT INTO events SELECT i,'codex/other/'||(i%10000),'other','{"type":"Stop","detail":"needle foreign"}' FROM n;
            """)
            for i in range(160):
                event = dict(type="PostToolUse", tool="Read", detail=f"needle result {i}", at=i+1,
                             message_id=f"result-{i}", private_data="hidden fixture field")
                db.execute("UPDATE events SET name=?,conversation=?,payload=? WHERE seq=?",
                           (record["journal_name"], "previous" if i % 2 else identity["conversation_id"],
                            json.dumps(event), 250 * i + 1))
        self.warm_source(messages=160)
        first = self.indexed(limit=16)
        self.assertEqual([r["message_id"] for r in first["results"]], [f"result-{i}" for i in range(159, 143, -1)])
        self.assertLessEqual(first["proof"]["files"], 3)
        self.assertEqual(first["proof"]["records"], 16)
        self.assertNotIn("hidden fixture field", json.dumps(first))
        self.assertNotIn(b"hidden fixture field", (self.state / "content-search-v1/index.sqlite3").read_bytes())
        with closing(sqlite3.connect(journal)) as db, db:
            db.execute("DELETE FROM events WHERE seq<=?", (250 * 143 + 1,))
        retired = self.indexed(limit=16, cursor=first["next_cursor"])
        self.assertEqual(retired["results"], [])
        self.assertTrue(retired["truncated"])
        self.assertEqual(retired["unavailable_sessions"], 1)
        # A retired window deterministically forces the legacy fallback even
        # on machines where the initial page already had complete coverage.
        fallback = retired["fallback"]["results"]
        self.assertTrue(fallback)
        self.assertNotIn("hidden fixture field", json.dumps(retired))
        preview = fallback[0]["event"]
        self.assertEqual(set(preview), {"type", "source", "message_id", "seq", "at", "detail"})
        self.assertEqual(preview["message_id"], fallback[0]["message_id"])
        self.assertEqual(preview["detail"], fallback[0]["content"])

    def hold_worker_launch(self, index):
        # This fixture drives its own --index-catchup slices. Hold this
        # private root's launch lock so the query cannot start a second
        # writer or consume the requeued row before we observe it. Detached
        # launch and contention are covered separately in test_search_recovery.
        launch = (index.parent / "launch.lock").open("xb")
        self.addCleanup(launch.close)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(launch.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            os.fchmod(launch.fileno(), 0o600)
            fcntl.flock(launch, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_active_writer_does_not_discard_verified_hits_when_a_live_source_grows(self):
        archive, _, _ = self.archive_fixture()
        _, _, transcript = self.fixture()
        self.warm_source(messages=2)
        index = self.state / "content-search-v1/index.sqlite3"
        self.hold_worker_launch(index)
        with transcript.open("a") as out:
            # Supersede the live hit. Its old body must stay hidden even when
            # we cannot write the requeue hint for this source.
            event = dict(type="event_msg", timestamp=43,
                         payload=dict(type="agent_message", id="public-one", message="changed"))
            out.write(json.dumps(event) + "\n")
        with closing(sqlite3.connect(index)) as writer:
            writer.execute("BEGIN IMMEDIATE")
            reply = self.indexed(limit=10)
            self.assertEqual([r["run_id"] for r in reply["results"]], [archive["run_id"]])
            self.assertEqual([r["run_id"] for r in reply["fallback"]["results"]], [archive["run_id"]])
            self.assertEqual(reply["unavailable_sessions"], 0)
            self.assertTrue(reply["truncated"])
            self.assertNotEqual(reply["index_coverage"]["state"], "unavailable")
            writer.rollback()

    def test_many_medium_histories_share_one_checked_map_without_hiding_fresh_changes(self):
        _, binding, transcript = self.fixture()
        self.warm_source()
        index = self.state / "content-search-v1/index.sqlite3"
        self.hold_worker_launch(index)
        bundle = index.parent / "codex-scan-bundle-v1"
        noise = (json.dumps(dict(type="response_item", payload=dict(
            type="function_call_output", output="PRIVATE_TOOL" + "x" * 64000))) + "\n") * 10
        record = json.loads(binding.read_text())
        event = json.loads(transcript.read_text())
        files = []
        for n in range(12):
            name = record["name"] + str(n)
            conversation = str(uuid.uuid4())
            path = self.root / (conversation + ".jsonl")
            files.append(path)
            marker = json.dumps(dict(type="session_meta", payload=dict(id=conversation))) + "\n"
            path.write_bytes((marker + noise + json.dumps(event) + "\n").encode())
            target = self.state / (hashlib.sha256(name.encode()).hexdigest() + ".json")
            target.write_text(json.dumps(dict(record, name=name, run_id=str(uuid.uuid4()),
                                               conversation_id=conversation, transcript=str(path))))

        def verify(query):
            fast = self.indexed(query, limit=20)["fallback"]
            skipped = fast["discovery"].pop("skipped_parse_bytes")
            plain = self.invoke(["--query", query, "--limit", "20"])
            self.assertEqual(fast, plain)
            return skipped, len(fast["results"])

        self.assertEqual(verify("needle"), (0, 13))
        saved = bundle.read_bytes()
        self.assertLessEqual(len(saved), 576 << 10)
        for value in [b"PRIVATE_TOOL", b"needle", str(files[0]).encode(), record["name"].encode()]:
            self.assertNotIn(value, saved)
        self.assertEqual(verify("public"), (12 * len(noise), 13))
        self.assertEqual(bundle.read_bytes(), saved)
        # A corrupt entry cannot suppress a message or poison its neighbors.
        bundle.write_bytes(saved[:-1] + bytes([saved[-1] ^ 1]))
        self.assertEqual(verify("public"), (11 * len(noise), 13))
        event["payload"]["message"] = "fresh correction"
        with files[0].open("a") as out:
            out.write(json.dumps(event) + "\n")
        self.assertEqual(verify("needle"), (11 * len(noise), 12))
        self.assertEqual(verify("correction"), (12 * len(noise), 1))
        bundle.write_bytes(saved[:-1])
        self.assertEqual(verify("correction"), (0, 1))

    def test_fresh_scan_maps_skip_only_validated_noise_across_queries_and_corrections(self):
        identity, _, transcript = self.fixture()
        self.warm_source()
        index = self.state / "content-search-v1/index.sqlite3"
        self.hold_worker_launch(index)
        tool = json.dumps(dict(type="response_item", payload=dict(
            type="function_call_output", output="PRIVATE_FIXTURE_TOOL" + "x" * 100000))) + "\n"

        def message(mid, text):
            return json.dumps(dict(type="event_msg", timestamp=55, payload=dict(
                type="agent_message", id=mid, message=text))) + "\n"

        marker = json.dumps(dict(type="session_meta", payload=dict(id=identity["conversation_id"]))) + "\n"
        with transcript.open("a") as out:
            out.write(tool * 24 + marker + message("new", "different phrase"))
            out.write(tool * 24 + message("public-one", "corrected reply"))
            out.write("malformed\n")

        first = self.indexed()["fallback"]
        self.assertEqual(first["results"], [])
        self.assertTrue(first["truncated"])
        self.assertEqual(first["discovery"]["skipped_parse_bytes"], 0)
        maps = list(index.parent.glob("codex-scan-??"))
        self.assertEqual(len(maps), 1)
        saved = maps[0].read_bytes()
        self.assertLessEqual(len(saved), 32800)
        for secret in [b"PRIVATE_FIXTURE_TOOL", b"different phrase", b"needle", str(transcript).encode()]:
            self.assertNotIn(secret, saved)
        for query, expected in [("different", ["new"]), ("needle", []), ("corrected", ["public-one"])]:
            hot = self.indexed(query)["fallback"]
            plain = self.invoke(["--query", query, "--limit", "2"])
            self.assertGreater(hot["discovery"].pop("skipped_parse_bytes"), 4 << 20)
            self.assertEqual(hot, plain)
            self.assertEqual([r["message_id"] for r in hot["results"]], expected)
        self.assertEqual(maps[0].read_bytes(), saved)

        maps[0].write_bytes(saved[:-1] + bytes([saved[-1] ^ 1]))
        repaired = self.indexed("different")["fallback"]
        self.assertEqual(repaired["discovery"]["skipped_parse_bytes"], 0)
        self.assertEqual(repaired["results"][0]["message_id"], "new")
        self.assertEqual(maps[0].read_bytes(), saved)

        with transcript.open("a") as out:
            out.write(message("appended", "needle at end"))
        grown = self.indexed()["fallback"]
        self.assertEqual(grown["discovery"]["skipped_parse_bytes"], 0)
        self.assertEqual(grown["results"][0]["message_id"], "appended")
        self.assertGreater(self.indexed()["fallback"]["discovery"]["skipped_parse_bytes"], 0)

        # A same-size replacement hides a foreign conversation marker inside
        # a former gap. Reusing the map would incorrectly expose its messages.
        original = transcript.read_bytes()
        foreign = json.dumps(dict(type="session_meta", payload=dict(id=str(uuid.uuid4())))).encode()
        changed = original.replace(tool.strip().encode(), foreign.ljust(len(tool.strip())), 1)
        self.assertNotEqual(changed, original)
        before = transcript.stat()
        replacement = transcript.with_suffix(".replacement")
        replacement.write_bytes(changed)
        os.utime(replacement, ns=(before.st_atime_ns, before.st_mtime_ns))
        replacement.replace(transcript)
        rejected = self.indexed()["fallback"]
        self.assertEqual(rejected["discovery"]["skipped_parse_bytes"], 0)
        self.assertEqual(rejected["results"], [])
        self.assertEqual(rejected["unavailable_sessions"], 1)

    def test_completed_v1_archive_requeues_only_when_its_activity_proof_is_missing_or_stale(self):
        identity, _, _ = self.archive_fixture()
        with closing(sqlite3.connect(self.state / "events.sqlite3")) as db, db:
            db.executescript("""
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
            """)
            event = dict(type="Stop", detail="archived activity sample", message_id="original", at=7)
            db.execute("INSERT INTO events VALUES(1,?,?,?)",
                       (identity["name"], identity["conversation_id"], json.dumps(event)))
        self.warm_source(messages=2)
        index = self.state / "content-search-v1/index.sqlite3"
        self.hold_worker_launch(index)
        for legacy_write in ["DELETE FROM activity_heads", "UPDATE input_cursors SET cursor=json_set(cursor,'$.seq',2)"]:
            with closing(sqlite3.connect(index)) as db, db:
                self.assertEqual(db.execute("SELECT done FROM catalog_queue").fetchall(), [(1,)])
                db.execute(legacy_write)
            blocked = self.indexed(query="activity sample")
            self.assertEqual(blocked["results"], [])
            self.assertTrue(blocked["truncated"])
            self.assertEqual(blocked["unavailable_sessions"], 1)
            self.assertFalse((index.parent / "worker-attempt.json").exists())
            with closing(sqlite3.connect(index)) as db:
                self.assertEqual(db.execute("SELECT done FROM catalog_queue").fetchall(), [(0,)])
            for _ in range(12):
                caught_up = self.invoke("--index-catchup")
                if caught_up["status"]["catalog"]["pending_paths"] == 0:
                    break
            restored = self.indexed(query="activity sample")
            self.assertEqual([r["message_id"] for r in restored["results"]], ["original"])

    @unittest.skipIf(os.name == "nt", "Unix symlink fixture")
    def test_activity_fallback_does_not_follow_a_replaced_journal_link(self):
        identity, _, _ = self.fixture()
        foreign = self.root / "other.sqlite3"
        with closing(sqlite3.connect(foreign)) as db, db:
            db.executescript("""
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
            """)
            db.execute("INSERT INTO events VALUES(1,?,?,?)",
                       (identity["name"], identity["conversation_id"],
                        json.dumps(dict(type="Stop", detail="other journal content", at=7))))
        (self.state / "events.sqlite3").symlink_to(foreign)
        reply = self.indexed(query="other journal")
        self.assertEqual(reply["results"], [])
        self.assertEqual(reply["fallback"]["results"], [])
        self.assertGreater(reply["fallback"]["unavailable_sessions"], 0)

    def test_indexed_kimi_uses_the_exact_unique_public_wire_without_an_engine(self):
        identity, binding, _ = self.fixture()
        binding.unlink()
        identity["name"] = "kimi/example/search"
        profile = self.root / "kimi-profile"
        workspace = profile / "sessions" / "workspace-a"
        wire = workspace / identity["conversation_id"] / "agents" / "main" / "wire.jsonl"
        wire.parent.mkdir(parents=True)
        (profile / "sessions" / "workspace-b").mkdir()
        event = dict(type="agent.message.appended", agentId="main", time=42000,
                     message=dict(meta=dict(messageId="kimi-public"), message=dict(role="assistant",
                                  content=[dict(type="think", think="PRIVATE_REASONING_BODY"),
                                           dict(type="text", text="needle kimi public message")])))
        wire.write_text(json.dumps(event) + "\n")
        binding = self.state / (hashlib.sha256(identity["name"].encode()).hexdigest() + ".json")
        binding.write_text(json.dumps({**identity, "version": 1, "agent": "kimi", "agent_home": str(profile), "cwd": str(self.state)}))
        before = wire.read_bytes()
        self.warm_source()
        reply = self.indexed()
        self.assertEqual(reply["results"][0]["message_id"], "kimi-public")
        self.assertEqual(reply["fallback"]["results"][0]["message_id"], "kimi-public")
        self.assertLessEqual(reply["proof"]["directory_entries"], 2000)
        self.assertEqual(wire.read_bytes(), before)
        raw = (self.state / "content-search-v1" / "index.sqlite3").read_bytes()
        self.assertNotIn(b"PRIVATE_REASONING_BODY", raw)
        # Adding a duplicate under an existing workspace changes only its child stamp.
        duplicate = profile / "sessions" / "workspace-b" / identity["conversation_id"] / "agents" / "main" / "wire.jsonl"
        duplicate.parent.mkdir(parents=True)
        duplicate.write_bytes(before)
        unavailable = self.indexed()
        self.assertEqual(unavailable["results"], [])
        self.assertEqual(unavailable["fallback"]["results"], [])
        self.assertGreater(unavailable["fallback"]["unavailable_sessions"], 0)

    @unittest.skipIf(os.name == "nt", "Unix private file permissions")
    def test_an_unsafe_copied_index_is_refused_and_uses_legacy_fallback(self):
        self.fixture()
        self.invoke("--index-catchup")
        index = self.state / "content-search-v1" / "index.sqlite3"
        index.chmod(0o644)
        reply = self.indexed()
        self.assertEqual(reply["index_coverage"]["state"], "unavailable")
        self.assertEqual(reply["fallback"]["results"][0]["message_id"], "public-one")
        self.assertEqual(index.stat().st_mode & 0o777, 0o644)

    def test_discovery_queues_paths_without_reading_or_claiming_indexed_content(self):
        _, binding, _ = self.fixture()
        binding.write_text("PRIVATE_BINDING_BODY_NEVER_STAGED")
        reply = self.invoke("--index-discover")
        self.assertTrue(reply["discovery"]["complete"])
        self.assertEqual(reply["status"]["catalog"]["queued_paths"], 1)
        self.assertEqual(reply["status"]["catalog"]["pending_paths"], 1)
        self.assertEqual(reply["status"]["coverage"]["messages"], 0)
        raw = (self.state / "content-search-v1" / "index.sqlite3").read_bytes()
        self.assertNotIn(b"PRIVATE_BINDING_BODY_NEVER_STAGED", raw)

    def test_activity_writer_can_keep_its_transaction_through_catchup_and_search(self):
        identity, _, transcript = self.archive_fixture()
        transcript.write_text("")
        with closing(sqlite3.connect(self.state / "events.sqlite3", isolation_level=None)) as writer:
            writer.executescript("""
                PRAGMA journal_mode=DELETE;
                CREATE TABLE events(seq INTEGER PRIMARY KEY,name TEXT,conversation TEXT,payload TEXT);
                CREATE INDEX events_session ON events(name,conversation,seq);
            """)
            event = dict(type="AgentMessage", detail="needle committed", message_id="visible", at=7)
            writer.execute("INSERT INTO events VALUES(1,?,?,?)",
                           (identity["name"], identity["conversation_id"], json.dumps(event)))
            self.invoke("--index-discover")
            # The worker must return while the writer still owns the file.
            # A temporary lock cannot mark this archive permanently done.
            writer.execute("BEGIN EXCLUSIVE")
            blocked = self.invoke("--index-catchup")
            self.assertTrue(writer.in_transaction)
            self.assertEqual(blocked["status"]["catalog"]["pending_paths"], 1)
            self.assertEqual(blocked["status"]["coverage"]["messages"], 0)
            writer.rollback()

            self.assertEqual(writer.execute("PRAGMA journal_mode=WAL").fetchone()[0], "wal")
            writer.execute("BEGIN IMMEDIATE")
            event.update(detail="needle uncommitted", message_id="private")
            writer.execute("UPDATE events SET payload=? WHERE seq=1", (json.dumps(event),))
            self.warm_source(messages=1)
            page = self.indexed()
            self.assertEqual([row["message_id"] for row in page["results"]], ["visible"])
            self.assertNotIn("uncommitted", json.dumps(page))
            self.assertTrue(writer.in_transaction)
            writer.commit()
            self.assertEqual(self.indexed()["results"], [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
