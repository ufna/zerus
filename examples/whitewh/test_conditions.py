"""Synthetic probe replies and disposable operators. No real GitHub or GUI invocation."""

from contextlib import closing, contextmanager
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

import conditions as observer
import configure
from test_roster import destinations
from test_whitewh import PAGE, token
import whitewh


SHA = "a" * 40
BUILD = dict(sourceDirty=False, sourceCommit=SHA, devBuildNumber=65)
CI = dict(repository=dict(full_name="sample/demo"), head_sha=SHA, id=48, status="completed", conclusion="success")
isolated = unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")


def reply(value):
    return json.dumps(value).encode()


class Probes(unittest.TestCase):
    def test_exact_run_identity_and_only_terminal_proof(self):
        target = observer._policy(Path("/example/gh"), commit=SHA, repo="sample/demo", run=48)
        with patch.dict(os.environ, {"GH_TOKEN": "fixture", "GH_HOST": "example.invalid"}), \
                patch.object(observer, "run_bounded", return_value=reply(CI)) as run:
            self.assertEqual(observer._observe(target, 15), "met")
            directory, args, env, data, size, timeout = run.call_args.args
            self.assertEqual(args, ["/example/gh", "api", "--hostname", "github.com", "--method", "GET",
                                    "/repos/sample/demo/actions/runs/48"])
            self.assertFalse({"GH_TOKEN", "GH_HOST"} & env.keys())
            self.assertEqual((directory, data, size, timeout), ("/", b"", 262144, 15))
            for change in (dict(repository={"full_name": "other/demo"}), dict(head_sha="b" * 40),
                           dict(id=48.0), dict(id=47), dict(status="in_progress"), dict(conclusion=None),
                           dict(conclusion="undecided"), dict(conclusion="skipped")):
                run.return_value = reply(dict(CI, **change))
                self.assertIsNone(observer._observe(target, 15), change)
            run.return_value = reply(dict(CI, conclusion="timed_out"))
            self.assertEqual(observer._observe(target, 15), "failed")
            run.side_effect = observer.ReviewError("git_timeout")
            self.assertIsNone(observer._observe(target, 15))

    def test_clean_matching_build_information_only(self):
        path = Path("/example/hgs-tray")
        with patch.object(observer, "run_bounded", return_value=reply(BUILD)) as run:
            for selection in ({"commit": SHA}, {"build": 65}, {"build": 64, "commit": SHA}):
                target = observer._policy(path, **selection)
                self.assertEqual(observer._observe(target, 15), "met")
            self.assertEqual(run.call_args.args[1], [str(path), "--build-info"])
            self.assertNotIn("HOME", run.call_args.args[2])
            for value in (b"{}", b"prefix " + reply(BUILD), b'{"a":1,"a":2}',
                          reply(dict(BUILD, devBuildNumber=True)), reply(dict(BUILD, devBuildNumber=63)),
                          reply(dict(BUILD, sourceCommit=SHA[:12])), reply(dict(BUILD, previewLabel="preview")),
                          reply(dict(BUILD, sourceDirty=True)), reply(dict(BUILD, sourceDirty=None))):
                run.return_value = value
                self.assertIsNone(observer._observe(target, 15))

    def test_no_free_form_query(self):
        for options in (dict(build=0), dict(commit="123"), dict(build=True), {}):
            with self.assertRaises(observer.ReviewError):
                observer._policy(Path("/example/hgs-tray"), **options)
        for options in (dict(repo="o/.."), dict(repo="a/b?q"), dict(repo="a/b/c"), dict(run=-1),
                        dict(build=1), dict(commit=None), dict(commit="0" * 40)):
            with self.assertRaises(observer.ReviewError):
                observer._policy(Path("/example/gh"), **dict(dict(repo="o/r", run=1, commit=SHA), **options))


class Watch(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.gui, self.gh = self.root / "hgs-tray", self.root / "gh"
        for file in (self.gui, self.gh):
            file.write_bytes(b"\x7fELF synthetic")
            file.chmod(0o700)
        source = configure.BASE
        review = dict(package="whitewh.teams", project=str(uuid.uuid4()), sha256=observer._sha(source.read_bytes()),
                      expires=int(time.time()) + 600, limit=128, targets=destinations(self.root, 4))
        self.host = observer.session_host.Host.prepare(self.root / "operator", source, review, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")
        self.host.state_dir.mkdir(mode=0o700)
        self.path = self.host.state_dir / "checkpoint"
        self.until = int(time.time()) + 300
        for name, value in (("add", "Example"), ("approve", None), ("open", "1"),
                            ("park", "external Watch sample/other --run 903")):
            self.click(name, value)
        probe = patch.object(observer, "run_bounded", return_value=reply(BUILD))
        self.probe = probe.start()
        self.addCleanup(probe.stop)

    def click(self, name, value=None):
        command = dict(PAGE, revision=whitewh.view(self.path, PAGE)["revision"], request=token(), id=name)
        if value:
            command["value"] = value
        self.assertEqual(whitewh.command(self.path, command), {"status": "applied"}, name)

    def task(self):
        with closing(sqlite3.connect(self.path)) as db:
            return json.loads(db.execute("SELECT data FROM task WHERE number=1").fetchone()[0])

    def review(self, ci=False):
        if ci:
            return observer.plan(self.host, 1, self.until, self.gh, repo="sample/demo", run=48, commit=SHA)
        return observer.plan(self.host, 1, self.until, self.gui, commit=SHA, build=65)

    def watch(self, review, host=None):
        return observer.watch(host or self.host, review, review["scopeSha256"], once=True)

    def test_cli_plan_status_and_wrong_approval(self):
        args = [sys.executable, "-IB", observer.__file__]
        base = ["--operator", str(self.host.root)]
        review = json.loads(subprocess.check_output([*args, "plan", *base, "--task", "1", "--until", str(self.until),
                                                    "--program", str(self.gui), "--commit", SHA, "--build", "65"]))
        self.assertEqual(self.review(), review)
        self.assertEqual(review["scope"]["label"], "Watch sample/other --run 903")
        self.assertEqual(review["scope"]["token"], self.task()["park"]["token"])
        for name in ("recover", "status"):
            result = subprocess.run([*args, name, *base, "--scope", review["scopeSha256"]],
                                    input=reply(review), capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads(result.stdout), {"status": "absent"})
        review["scope"]["target"]["build"] = 1
        with self.assertRaisesRegex(observer.ReviewError, "changed_review"):
            self.watch(review)
        self.probe.assert_not_called()
        self.assertFalse(self.host._has("notifications"))
        self.assertFalse(list(self.host.root.glob("condition*")))

    def test_insecure_installations_and_changed_ci_binary(self):
        review = self.review(True)
        self.gh.write_bytes(b"\x7fELF changed")
        with self.assertRaisesRegex(observer.ReviewError, "changed_review"):
            self.watch(review)
        self.gui.chmod(0o777)
        with self.assertRaises(observer.ReviewError):
            self.review()
        self.gui.unlink()
        self.gui.symlink_to(self.gh)
        with self.assertRaises(observer.ReviewError):
            self.review()
        self.gui.unlink()
        self.gui.write_bytes(b"#!/bin/sh\n")
        self.gui.chmod(0o700)
        with self.assertRaises(observer.ReviewError):
            self.review()
        self.probe.assert_not_called()

    def test_slow_poll_limits_persist_and_label_cannot_control_queries(self):
        review = self.review(True)
        self.probe.side_effect = observer.ReviewError("git_timeout")
        self.assertEqual(self.watch(review), {"status": "waiting"})
        stamp = self.host.root / "condition-1.clock"
        with closing(observer.session_host.Host(self.host.root, cli="/usr/bin/false")) as reopened:
            for age in (0, 80, 121):
                os.utime(stamp, (time.time(), time.time() - age))
                self.assertEqual(self.watch(review, reopened), {"status": "waiting"})
                self.assertEqual(self.probe.call_count, 2 if age == 121 else 1)
        self.assertEqual(self.probe.call_args.args[1][-1], "/repos/sample/demo/actions/runs/48")
        self.assertFalse(self.host._has("notifications"))
        self.assertEqual(self.task()["state"], "parked")

    def test_stale_wait_during_probe_and_untrusted_clock(self):
        review = self.review()
        clock = self.host.root / "condition-1.clock"
        clock.symlink_to(self.gui)
        with self.assertRaises(OSError):
            self.watch(review)
        clock.unlink()
        self.probe.assert_not_called()

        def repark(*args):
            with self.host._lock():
                self.click("unpark")
                self.click("park", "external Watch sample/other --run 903")
            return reply(BUILD)

        self.probe.side_effect = repark
        with self.assertRaisesRegex(observer.ReviewError, "changed_review"):
            self.watch(review)
        self.assertFalse(self.host._has("notifications"))

    def test_changed_binary_during_probe_and_expiry(self):
        review = self.review()

        def replace(*args):
            self.gui.write_bytes(b"\x7fELF replacement")
            return reply(BUILD)

        self.probe.side_effect = replace
        with self.assertRaisesRegex(observer.ReviewError, "changed_program"):
            self.watch(review)
        self.assertEqual(self.watch(review), {"status": "waiting"})
        self.assertEqual(self.probe.call_count, 1)
        with patch.object(time, "time", return_value=self.until + 1):
            self.assertEqual(self.watch(review), {"status": "expired"})
        self.assertFalse(self.host._has("notifications"))

    def test_deadline_and_revocation_fence_inflight_probes(self):
        review = self.review()
        with patch.object(observer, "time", wraps=time) as clock:
            def expired(*args):
                clock.monotonic.return_value = time.monotonic() + 301
                return reply(BUILD)

            self.probe.side_effect = expired
            self.assertEqual(self.watch(review), {"status": "expired"})
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='revoked'")
        with self.assertRaisesRegex(observer.ReviewError, "inactive_operator"):
            self.watch(review)
        self.assertFalse(self.host._has("notifications"))
        self.assertEqual(self.probe.call_count, 1)

    @isolated
    def test_installed_update_wakes_once_and_repeated_watch_only_reads(self):
        review = self.review()
        self.probe.side_effect = [reply(dict(BUILD, devBuildNumber=1)), reply(BUILD)]

        def updated(delay):
            self.assertEqual(delay, 60)
            stamp = self.host.root / "condition-1.clock"
            os.utime(stamp, (time.time(), time.time() - 61))
            self.gui.write_bytes(b"\x7fELF new installation")

        with patch.object(observer, "time", wraps=time) as clock:
            clock.sleep.side_effect = updated
            result = observer.watch(self.host, review, review["scopeSha256"])
        self.assertEqual(result, {"status": "applied", "result": "met"})
        self.assertEqual(self.task()["state"], "queued")
        with patch.object(self.host, "notify", side_effect=AssertionError):
            self.assertEqual(self.watch(review), result)
        self.assertEqual(self.probe.call_count, 2)
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM notifications").fetchone()[0], 1)
        self.assertEqual(self.host.db.execute("SELECT count(*) FROM effects").fetchone()[0], 0)

    @isolated
    def test_lost_ci_failure_recovered_from_original_notification(self):
        review = self.review(True)
        self.probe.return_value = reply(dict(CI, conclusion="failure"))
        original = self.host._worker

        @contextmanager
        def lost():
            with original() as child:
                yield child
            raise observer.channel.ProtocolError("lost reply")

        with patch.object(self.host, "_worker", lost):
            self.assertEqual(self.watch(review), {"status": "unknown", "result": "failed"})
        self.assertTrue(self.host.unsettled())
        self.assertEqual(self.watch(review), {"status": "unknown", "result": "failed"})
        answer = observer.status(self.host, review, review["scopeSha256"], recover=True)
        self.assertEqual(answer, {"status": "applied", "result": "failed"})
        self.assertEqual(self.task()["state"], "held")
        self.assertFalse(self.host.unsettled())
        self.assertEqual(self.probe.call_count, 1)

    @isolated
    def test_incomplete_invocation_is_never_delivered_on_recovery(self):
        review = self.review()
        with patch.object(self.host, "_worker", side_effect=observer.channel.ProtocolError("lost")):
            self.assertEqual(self.watch(review)["status"], "unknown")
        self.assertEqual(observer.status(self.host, review, review["scopeSha256"], recover=True)["status"], "refused")
        self.assertEqual(self.watch(review)["status"], "refused")
        self.assertEqual(self.task()["state"], "parked")
        self.assertEqual(self.probe.call_count, 1)


if __name__ == "__main__":
    unittest.main()
