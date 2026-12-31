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
from test_whitewh import PAGE, token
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

    def click(self, name):
        event = dict(PAGE, revision=whitewh.view(self.path, PAGE)["revision"], request=token(), id=name)
        self.assertEqual(whitewh.command(self.path, event), {"status": "applied"})

    def watch(self, limit=2):
        return intake.Watch(self.host, intake.plan(self.host, self.title, limit, self.expires))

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
