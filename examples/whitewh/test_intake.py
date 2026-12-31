from contextlib import closing, contextmanager
from io import BytesIO, StringIO
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import configure
import intake
from test_roster import destinations
from test_whitewh import Operator, PAGE, token
import whitewh


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
class Intake(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        source = configure.BASE
        review = dict(package="whitewh.teams", project=str(uuid.uuid4()), sha256=intake._sha(source.read_bytes()),
                      expires=int(time.time()) + 600, limit=128, targets=destinations(self.root, 4))
        self.host = intake.session_host.Host.prepare(self.root / "host", source, review, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        # Only the notification channel is live. No owner credential or running agent.
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")
        self.host.state_dir.mkdir(mode=0o700)
        self.path = self.host.state_dir / "checkpoint"
        self.expires = int(time.time()) + 90
        self.title = "Investigate degraded service"
        for action in ("phases", "mode", "home", "approve"):
            self.click(action)

    def click(self, name, value=None):
        event = dict(PAGE, revision=whitewh.view(self.path, PAGE)["revision"], request=token(), id=name)
        if value is not None:
            event["value"] = value
        self.assertEqual(whitewh.command(self.path, event), {"status": "applied"})

    def watch(self, limit=2):
        return intake.Watch(self.host, intake.plan(self.host, self.title, limit, self.expires))

    def tasks(self):
        with closing(sqlite3.connect(self.path)) as db:
            return [json.loads(row[0]) for row in db.execute("SELECT data FROM task ORDER BY number")]

    def team(self):
        with whitewh.store(self.path) as db:
            return whitewh.team(db)

    def drain(self, owner):
        # Scripted port only. Never pump the operator's owner loop.
        for _ in range(45):
            owner.reset()
            if whitewh.native_step(self.path, owner)["status"] == "open":
                return
        self.fail("Synthetic worker did not finish")

    def test_cli_five_titles_one_notification_scoped_to_the_reviewed_phase(self):
        self.click("phases")
        self.click("close")
        self.click("phases")
        self.click("extend", "Queue")
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")
        self.click("phases")
        self.click("select", "1")
        names = ["Service: check", "Investigate urgent-batch 1:Z", "ж" * 54, '"' * 96, "\\" * 96]
        args = [sys.executable, "-IB", intake.__file__, "plan", "--operator", str(self.host.root),
                "--limit", "2", "--expires", str(self.expires)]
        for title in names:
            args.extend(["--title", title])
        review = json.loads(subprocess.check_output(args))
        self.assertEqual(review["scope"]["titles"], names)
        self.assertEqual(review["scope"]["phase"], 2)
        watch = intake.Watch(self.host, review)
        self.assertLessEqual(len(watch.payload.encode()), 1024)
        req = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(dict(req, titles=names)), {"status": "refused"})
        for _ in range(2):
            self.assertEqual(watch.submit(req), {"status": "applied"})
        tasks = self.tasks()
        self.assertEqual([task["text"] for task in tasks], names)
        self.assertEqual([task["position"] for task in tasks], [1, 2, 3, 4, 5])
        self.assertTrue(all(task["phase"] == 2 and task["batch"] == 5 and task["urgent"] and
                            task["pipeline"] == "docs" and task["deps"] == [] for task in tasks))
        self.assertEqual(len({t["admitted"] for t in tasks}), 1)
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM notifications").fetchone()[0], 1)
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM effects").fetchone()[0], 0)
        with whitewh.store(self.path) as db:
            self.assertEqual(whitewh.team(db)["selected"], 1)
            self.assertEqual(whitewh.checkpoint_version(db), 201)
        self.assertEqual(intake.recover(self.host, review, req["request"]), {"status": "applied"})
        self.assertEqual(len(self.tasks()), 5)

    def test_validate_bundle_cardinality_and_every_title_before_issue(self):
        for bad in ([], ["x"] * 6, ["First", ""], ["First", "x" * 97], ["First", "ж" * 55],
                    ["First", "[1] Add dependency"], ["First", "second\nthird"], ["First", " space"],
                    ["First", {"title": "Override", "pipeline": "none"}], [None], True):
            with self.subTest(bad=bad), self.assertRaises(intake.ReviewError):
                intake.plan(self.host, bad, 1, self.expires)
        with self.assertRaisesRegex(intake.ReviewError, "task_limit"):
            intake.plan(self.host, ["A", "B", "C", "D", "E"], 13, self.expires)
        self.assertEqual(intake.plan(self.host, [self.title], 1, self.expires),
                         intake.plan(self.host, self.title, 1, self.expires))
        self.assertFalse(self.tasks())

    def test_existing_single_title_watch_can_receive_two_distinct_active_incidents(self):
        watch = self.watch(2)
        for _ in range(2):
            self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "applied"})
        self.assertEqual([task["text"] for task in self.tasks()], [self.title, self.title])
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "limit"})

    def test_scoped_phase_cli_keeps_original_free_and_inline_approvals(self):
        self.click("phases")
        self.click("auto", "1")
        self.click("home")
        self.click("append", "Normal work")
        original = self.team()["phases"][0]
        normal = self.tasks()[0]
        inline = self.watch(1)
        args = [sys.executable, "-IB", intake.__file__, "plan", "--operator", str(self.host.root),
                "--limit", "2", "--expires", str(self.expires), "--separate-phase"]
        names = ["Check " + "A" * 90, "ж" * 54, "\\" * 96, '"' * 96, "Report"]
        for title in names:
            args.extend(["--title", title])
        review = json.loads(subprocess.check_output(args))
        scope = review["scope"]
        self.assertEqual((scope["version"], scope["separatePhase"], scope["phase"]), (3, True, 1))
        self.assertEqual(scope["policy"]["phase"], original)
        watch = intake.Watch(self.host, review)
        # A prefix alone must never change whether approval bypasses a barrier.
        for old, new in ((inline, "urgent-phase"), (watch, "urgent-batch")):
            value = new + " " + old.payload.split(" ", 1)[1]
            self.assertEqual(whitewh.notify(self.path, dict(request=token(), value=value)), {"status": "stale"})
        first = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(dict(first, phase=1)), {"status": "refused"})
        self.assertEqual(watch.submit(first), {"status": "applied"})
        self.assertEqual(watch.submit(first), {"status": "applied"})
        m = self.team()
        self.assertEqual((m["selected"], m["screen"], m["phases"][0]), (1, "home", original))
        phase = m["phases"][1]
        self.assertEqual((phase["urgent_of"], phase["intake"]), (1, review["scopeSha256"]))
        self.assertTrue(phase["released"] and not phase["barrier"] and not phase.get("free"))
        first_task, *incident = self.tasks()
        self.assertEqual(first_task, normal)
        self.assertEqual([task["text"] for task in incident], names)
        self.assertTrue(all(task["phase"] == 2 and task["admitted"] == phase["revision"] and task["urgent"]
                            and task["batch"] == 5 and task["deps"] == [] for task in incident))
        self.assertEqual([task["position"] for task in incident], [1, 2, 3, 4, 5])
        self.click("phases")
        self.click("select", "2")
        self.assertEqual(inline.submit(dict(key=inline.key, request=token())), {"status": "applied"})
        self.assertEqual(self.tasks()[-1]["phase"], 1)
        self.assertEqual(self.team()["selected"], 2)
        self.click("phases")
        self.click("select", "1")
        self.click("append", "Still open")
        self.assertEqual(self.tasks()[-1]["phase"], 1)
        self.click("phases")
        self.click("close")
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "stale"})
        self.assertEqual(len(self.team()["phases"]), 2)

    def test_single_phase_quota_survives_rekey_and_waits_for_acceptance(self):
        review = intake.plan(self.host, self.title, 2, self.expires, separate_phase=True)
        watch = intake.Watch(self.host, review)
        first = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(first), {"status": "applied"})
        watch = intake.Watch(self.host, review)
        refused = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(refused), {"status": "refused"})
        self.assertEqual(len(self.tasks()), 1)
        owner = Operator()
        self.drain(owner)
        self.assertEqual(watch.submit(refused), {"status": "refused"})
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "applied"})
        self.drain(owner)
        self.assertEqual([t["phase"] for t in self.tasks()], [2, 3])
        with self.assertRaisesRegex(intake.ReviewError, "phase_limit"):
            intake.Watch(self.host, review)
        # The guest also counts admissions, independently of the companion's process key.
        self.assertEqual(self.host.notify(token(), watch.payload), {"status": "refused"})
        self.assertEqual(intake.recover(self.host, review, first["request"]), {"status": "applied"})
        self.assertEqual(len(self.team()["phases"]), 3)

    def test_separate_phase_rollback_includes_checkpoint_level_and_prior_releases(self):
        self.click("append", "Already approved")
        before, tasks = self.team(), self.tasks()
        # Three work/review pairs and three distinct starts require nine effects.
        for budget, expected in ((8, "refused"), (9, "applied")):
            with self.host.db:
                self.host.db.execute("UPDATE installation SET budget=?", (budget,))
            review = intake.plan(self.host, ["Measure", "Fix"], 1, self.expires, separate_phase=True)
            watch = intake.Watch(self.host, review)
            request = token()
            self.assertEqual(watch.submit(dict(key=watch.key, request=request)), {"status": expected})
            self.assertEqual(intake.recover(self.host, review, request), {"status": expected})
            with whitewh.store(self.path) as db:
                self.assertEqual(whitewh.checkpoint_version(db), 301 if expected == "applied" else 1)
            if expected == "refused":
                self.assertEqual((self.team(), self.tasks()), (before, tasks))
        self.assertEqual([t["phase"] for t in self.tasks()], [1, 2, 2])
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM effects").fetchone()[0], 0)

    def test_separate_phase_lost_reply_and_capacity_refuse_partial_work(self):
        with self.assertRaisesRegex(intake.ReviewError, "phase_limit"):
            intake.plan(self.host, self.title, 8, self.expires, separate_phase=True)
        review = intake.plan(self.host, self.title, 7, self.expires, separate_phase=True)
        watch = intake.Watch(self.host, review)
        worker = self.host._worker

        @contextmanager
        def disconnected():
            with worker() as child:
                yield child
            raise intake.channel.ProtocolError("lost reply")

        request = token()
        with patch.object(self.host, "_worker", disconnected):
            self.assertEqual(watch.submit(dict(key=watch.key, request=request)), {"status": "unknown"})
        self.assertEqual(intake.recover(self.host, review, request), {"status": "applied"})
        self.assertEqual(len(self.team()["phases"]), 2)
        # Reopening with six slots left must credit the first admitted phase.
        self.assertEqual(intake.Watch(self.host, review).payload, watch.payload)
        owner = Operator()
        for _ in range(6):
            self.click("phases")
            self.click("urgent-phase", "Owner incident")
            self.click("phases")
            self.click("select", "1")
        self.drain(owner)
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "refused"})
        self.assertEqual((len(self.team()["phases"]), len(self.tasks())), (8, 7))
        self.assertEqual(intake.recover(self.host, review, request), {"status": "applied"})
        self.click("append", "Free phase still open")
        self.assertEqual(self.tasks()[-1]["phase"], 1)

    def test_one_unfinished_bundle_and_stable_decision_per_request_even_after_restart(self):
        review = intake.plan(self.host, ["Audit", "Repair"], 3, self.expires)
        watch = intake.Watch(self.host, review)
        first = dict(key=watch.key, request=token())
        duplicate = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(first), {"status": "applied"})
        self.assertEqual(watch.submit(duplicate), {"status": "refused"})
        self.assertEqual(watch.submit(first), {"status": "applied"})
        owner = Operator()
        self.drain(owner)
        self.assertEqual(watch.submit(duplicate), {"status": "refused"})
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "applied"})
        self.assertEqual(len(self.tasks()), 4)
        self.drain(owner)
        reopened = intake.Watch(self.host, review)
        self.assertEqual(reopened.submit(dict(key=reopened.key, request=token())), {"status": "applied"})
        self.drain(owner)
        self.assertEqual(reopened.submit(dict(key=reopened.key, request=token())), {"status": "refused"})
        self.assertEqual(len(self.tasks()), 6)

    def test_whole_bundle_rolls_back_if_last_assignment_is_unavailable(self):
        with whitewh.store(self.path) as db:
            p = whitewh.Project(db)
            p.meta["unavailable"] = [3]
            p.save()
        review = intake.plan(self.host, ["Possible", "Unavailable"], 1, self.expires)
        watch = intake.Watch(self.host, review)
        req = dict(key=watch.key, request=token())
        self.assertEqual(watch.submit(req), {"status": "refused"})
        self.assertEqual(intake.recover(self.host, review, req["request"]), {"status": "refused"})
        self.assertFalse(self.tasks())
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM effects").fetchone()[0], 0)

    def test_shared_starts_count_once_and_a_partial_fit_has_no_side_effect(self):
        names = ["Write", "Check"]
        # Two worker starts, one shared reviewer start and four sends.
        for budget, expected in ((6, "refused"), (7, "applied")):
            with self.host.db:
                self.host.db.execute("UPDATE installation SET budget=?", (budget,))
            review = intake.plan(self.host, names, 1, self.expires)
            self.assertEqual(review["scope"]["ceiling"], budget)
            watch = intake.Watch(self.host, review)
            self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": expected})
            self.assertEqual(len(self.tasks()), 2 if expected == "applied" else 0)

    def test_malformed_or_changed_packet_never_becomes_a_different_instruction(self):
        review = intake.plan(self.host, ["First", "Second"], 2, self.expires)
        packet = intake.payload(review["scope"])
        for value in (packet[:-1], packet + "1:X", packet.replace("First", "Other"),
                      packet.replace("5:First", "05:First"), packet.replace("6:Second", "6:[1] Go")):
            reply = whitewh.notify(self.path, dict(request=token(), value=value))
            self.assertIn(reply["status"], ("refused", "stale"))
            self.assertFalse(self.tasks())
        watch = intake.Watch(self.host, review)
        self.click("phases")
        self.click("auto", "1")
        self.assertEqual(watch.submit(dict(key=watch.key, request=token())), {"status": "stale"})
        self.assertFalse(self.tasks())
        self.assertEqual(intake.plan(self.host, self.title, 1, self.expires)["scope"]["phase"], 1)

    def test_recover_bundle_after_lost_reply_and_scope_change_without_replay(self):
        review = intake.plan(self.host, ["Measure", "Diagnose", "Report"], 1, self.expires)
        watch = intake.Watch(self.host, review)
        worker = self.host._worker

        @contextmanager
        def disconnected():
            with worker() as child:
                yield child
            raise intake.channel.ProtocolError("lost reply")

        request = token()
        with patch.object(self.host, "_worker", disconnected):
            self.assertEqual(watch.submit(dict(key=watch.key, request=request)), {"status": "unknown"})
        self.assertEqual(len(self.tasks()), 3)
        self.assertEqual(intake.recover(self.host, review, request), {"status": "applied"})
        self.click("phases")
        self.click("close")
        self.assertEqual(intake.recover(self.host, review, request), {"status": "applied"})
        self.assertEqual(len(self.tasks()), 3)

    def test_recover_original_single_title_notification_format(self):
        old = intake.plan(self.host, self.title, 1, self.expires)["scope"]
        for key in ("version", "ceiling"):
            del old[key]
        for key in ("phase", "unavailable", "name"):
            del old["policy"][key]
        digest = intake._sha(whitewh.encode(old["policy"]).encode())
        packet = f"urgent 1 {self.expires} {digest} {self.title}"
        request = token()
        review = dict(scope=old, scopeSha256=intake._sha(intake.canonical(old)))
        self.assertEqual(self.host.notify(intake.identity(old, request), packet), {"status": "applied"})
        self.assertEqual(intake.recover(self.host, review, request), {"status": "applied"})
        self.assertEqual([task["text"] for task in self.tasks()], [self.title])

    def test_only_approved_title_and_limit_across_duplicate_requests(self):
        watch = self.watch(1)
        request = dict(key=watch.key, request=token())
        for invalid in [dict(request, title="Other"), dict(request, key="invalid"), {}, None]:
            self.assertEqual(watch.submit(invalid)["status"], "refused")
        self.assertEqual(watch.submit(request)["status"], "applied")
        self.assertEqual(watch.submit(request)["status"], "applied")
        self.assertEqual(watch.submit(dict(request, request=token()))["status"], "limit")
        with closing(sqlite3.connect(self.path)) as db:
            task, = [json.loads(row[0]) for row in db.execute("SELECT data FROM task")]
        self.assertTrue(task["urgent"])
        self.assertEqual((task["text"], task["state"]), (self.title, "queued"))
        for path in (self.path, self.host.root / "operator.db"):
            self.assertNotIn(watch.key.encode(), path.read_bytes())

    def test_expiry_and_phase_close(self):
        watch = self.watch()
        with patch.object(time, "monotonic", return_value=watch.until + 1):
            self.assertEqual(watch.submit(dict(key=watch.key, request=token()))["status"], "expired")
        self.click("phases")
        self.click("close")
        self.assertEqual(watch.submit(dict(key=watch.key, request=token()))["status"], "stale")
        with self.assertRaisesRegex(intake.ReviewError, "open_free"):
            self.watch()

    def test_process_key_and_fixed_private_frame(self):
        watch = self.watch()
        source = (json.dumps(dict(key=watch.key, request=token())) + "\n").encode()
        target = StringIO()
        duplicate = b'{"request":"first",' + source[1:]
        intake.serve(watch, BytesIO(b"{}\n" + duplicate + source + b"X" * 800), target)
        key, refused, conflict, applied = map(json.loads, target.getvalue().splitlines())
        self.assertEqual(key, {"key": watch.key})
        self.assertEqual((refused["status"], applied["status"]), ("refused", "applied"))
        self.assertEqual(conflict, refused)
        self.assertEqual(self.watch().submit(json.loads(source))["status"], "refused")

    def test_cli_and_changed_policy(self):
        args = [sys.executable, "-IB", intake.__file__, "plan", "--operator", str(self.host.root),
                "--title", self.title, "--limit", "3", "--expires", str(self.expires)]
        plan = json.loads(subprocess.check_output(args))
        watch = intake.Watch(self.host, plan)
        with whitewh.store(self.path) as db:
            p = whitewh.Project(db)
            p.meta["default"] = "code"
            p.save()
        self.assertEqual(watch.submit(dict(key=watch.key, request=token()))["status"], "stale")
        with self.assertRaisesRegex(intake.ReviewError, "different_proposal"):
            intake.Watch(self.host, plan)

    def test_dead_watcher_before_or_after_guest_commit_is_resolved_without_a_key(self):
        review = intake.plan(self.host, self.title, 2, self.expires)
        watch = intake.Watch(self.host, review)
        worker = self.host._worker
        self.assertEqual(intake.recover(self.host, review, token())["status"], "absent")
        for committed in (False, True):
            @contextmanager
            def lost():
                if committed:
                    with worker() as child:
                        yield child
                raise intake.channel.ProtocolError("operator stopped")

            request = token()
            with patch.object(self.host, "_worker", lost):
                result = watch.submit(dict(key=watch.key, request=request))
            self.assertEqual(result["status"], "unknown")
            self.assertTrue(self.host.unsettled())
            command = [sys.executable, "-IB", intake.__file__, "recover", "--operator", str(self.host.root),
                       "--request", request]
            replay = json.loads(subprocess.check_output(command, input=json.dumps(review).encode()))
            self.assertEqual(replay, {"status": "applied" if committed else "refused"})
            self.assertFalse(self.host.unsettled())
            self.assertEqual(intake.recover(self.host, review, request), replay)
            with closing(sqlite3.connect(self.path)) as db:
                self.assertEqual(db.execute("SELECT count(*) FROM task").fetchone()[0], int(committed))


if __name__ == "__main__":
    unittest.main()
