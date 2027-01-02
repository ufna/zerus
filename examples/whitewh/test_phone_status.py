"""Use temporary operator journals with a scripted transport. No mobile connection."""

from contextlib import closing
import fcntl
import os
import sqlite3
import subprocess
import sys
import time
import unittest
from unittest.mock import Mock, patch
import uuid

import phone_status
import test_attention


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class PhoneStatus(unittest.TestCase):
    def setUp(self):
        source = self.source = test_attention.Queue()
        self.addCleanup(source.doCleanups)
        source.setUp()
        source.click("add", test_attention.PRIVATE)
        self.home = source.root.parent
        self.journal = source.root / "operator.db"
        with closing(sqlite3.connect(self.journal)) as db:
            self.generation, self.deadline = db.execute("SELECT generation,expires FROM installation").fetchone()
        self.ready = Mock()
        self.session = self.create()
        self.path = self.session.path
        self.assertFalse(self.path.parent.exists())

    def create(self, **args):
        return phone_status.Status(args.get("home", self.home), args.get("generation", self.generation),
                                   args.get("deadline", self.deadline), self.ready)

    def watch(self, wait, session=None):
        worker = session or self.session
        with patch.object(phone_status.attention.control.session_host.Host, "__init__", side_effect=AssertionError), \
                patch.object(subprocess, "Popen", side_effect=AssertionError), \
                patch.object(worker.stop, "wait", side_effect=wait):
            worker.run()
        self.assertTrue(worker.closed.is_set())

    def test_only_bounded_local_readings_are_published(self):
        paths = (self.journal, self.source.team.path)
        before = [p.read_bytes() for p in paths]
        self.assertEqual(self.session.link, f"[WhiteWh status]({self.path.as_uri()})")
        self.assertNotEqual(self.create().path, self.path)
        self.assertEqual(self.path.name, "status.txt")

        def verify(delay):
            self.ready.assert_called_once_with()
            self.assertEqual(delay, 30)
            self.assertEqual(self.path.parent.stat().st_mode & 0o777, 0o700)
            self.assertEqual(self.path.stat().st_mode & 0o777, 0o600)
            text = self.path.read_text()
            self.assertIn("Stale after", text)
            self.assertIn("Draft / phase 1 / tasks 1", text)
            self.assertNotIn("http", text)
            for value in (test_attention.PRIVATE, self.generation, str(self.home),
                          *self.source.source.secrets, *self.source.team.owner.targets):
                self.assertNotIn(value, text)
            self.session.stop.set()

        self.watch(verify)
        self.assertEqual([p.read_bytes() for p in paths], before)
        self.assertFalse(self.path.parent.exists())
        with self.assertRaises(ValueError):
            self.session.run()

    def test_refresh_replaces_the_whole_reading_and_reuses_the_link(self):
        old = []

        def update(delay):
            if not old:
                old.append(self.enterContext(self.path.open()))
                self.source.click("add", "another private topic")
            else:
                self.assertIn("phase 1 / tasks 1", old[0].read())
                self.assertIn("phase 1 / tasks 2", self.path.read_text())
                self.assertNotIn("private topic", self.path.read_text())
                self.session.stop.set()

        self.watch(update)
        self.ready.assert_called_once_with()
        self.assertFalse(self.path.parent.exists())

    def test_busy_team_waits_for_a_valid_snapshot(self):
        directory = os.open(self.source.root, os.O_DIRECTORY | os.O_RDONLY)
        self.addCleanup(os.close, directory)
        fcntl.flock(directory, fcntl.LOCK_EX)
        attempts = []

        def release(delay):
            attempts.append(delay)
            if len(attempts) == 1:
                self.ready.assert_not_called()
                self.assertFalse(self.path.exists())
                fcntl.flock(directory, fcntl.LOCK_UN)
            else:
                self.assertTrue(self.path.exists())
                self.session.stop.set()

        self.watch(release)
        self.assertEqual(attempts, [3, 30])

    def test_long_lock_removes_the_stale_file(self):
        directory = os.open(self.source.root, os.O_DIRECTORY | os.O_RDONLY)
        self.addCleanup(os.close, directory)
        with patch.object(time, "monotonic", return_value=1000) as clock:
            def wait(delay):
                self.assertTrue(self.path.exists())
                fcntl.flock(directory, fcntl.LOCK_EX)
                clock.return_value += delay

            with self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
                self.watch(wait)
            self.assertEqual(clock.return_value, 1060)
        self.assertFalse(self.path.parent.exists())

    def test_replacing_journal_with_identical_bytes_stops_the_worker(self):
        def replace(delay):
            copy = self.home / "journal-copy"
            copy.touch(mode=0o600)
            copy.write_bytes(self.journal.read_bytes())
            copy.replace(self.journal)

        with self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
            self.watch(replace)
        self.assertFalse(self.path.parent.exists())

    def test_wrong_generation_and_preexisting_destinations_never_publish(self):
        other = self.create(generation=str(uuid.uuid4()))
        with self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
            self.watch(AssertionError, other)
        self.assertFalse(other.path.parent.exists())
        self.assertTrue(other.closed.is_set())
        self.path.parent.mkdir(mode=0o700)
        self.path.write_text("untouched")
        with self.assertRaises(ValueError):
            self.watch(AssertionError)
        self.assertEqual(self.path.read_text(), "untouched")
        self.ready.assert_not_called()

    def test_revoke_or_changed_generation_ends_publication(self):
        for field, value in (("state", "revoked"), ("generation", str(uuid.uuid4()))):
            session = self.create()

            def change(delay):
                self.assertTrue(session.path.exists())
                with closing(sqlite3.connect(self.journal)) as db, db:
                    db.execute(f"UPDATE installation SET {field}=?", (value,))

            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
                self.watch(change, session)
            self.assertFalse(session.path.parent.exists())
            with closing(sqlite3.connect(self.journal)) as db, db:
                db.execute("UPDATE installation SET generation=?, state='active'", (self.generation,))

    def test_expiry_before_start_and_during_read(self):
        self.watch(AssertionError, self.create(deadline=int(time.time()) - 1))
        clock = int(time.time())
        with patch.object(time, "time", return_value=clock) as now:
            read = phone_status.attention.report

            def expire(*args, **kw):
                result = read(*args, **kw)
                now.return_value = self.deadline
                return result

            with patch.object(phone_status.attention, "report", expire):
                self.watch(AssertionError)
        self.assertFalse(self.path.parent.exists())
        self.ready.assert_not_called()

    def test_moved_directory_and_symlinked_home_never_redirect_publication(self):
        alias = self.home / "alias"
        alias.symlink_to(self.home, target_is_directory=True)
        with self.assertRaises(ValueError):
            self.watch(AssertionError, self.create(home=alias))
        outside = self.home / "unrelated"
        outside.mkdir(mode=0o700)
        other = outside / "status.txt"
        other.write_text("untouched")

        def redirect(delay):
            self.path.parent.rename(self.home / "moved")
            self.path.parent.symlink_to(outside, target_is_directory=True)

        with self.assertRaises(ValueError):
            self.watch(redirect)
        self.assertTrue(self.path.parent.is_symlink())
        self.assertEqual(other.read_text(), "untouched")

    def test_foreign_or_modified_file_survives_refresh_and_stop(self):
        other = self.home / "other"
        other.write_text("private")
        for method in ("symlink", "overwrite", "replace", "link"):
            session = self.create()
            path = session.path

            def change(delay):
                if method == "symlink":
                    path.unlink()
                    path.symlink_to(other)
                elif method == "link":
                    os.link(path, path.with_name("copy"))
                else:
                    if method == "replace":
                        path.unlink()
                        path.touch(mode=0o600)
                    path.write_text("private")

            with self.subTest(method=method), self.assertRaises(ValueError):
                self.watch(change, session)
            if method == "link":
                self.assertTrue(os.path.samefile(path, path.with_name("copy")))
            else:
                self.assertEqual(path.read_text(), "private")
            self.assertEqual(other.read_text(), "private")

    def test_atomic_save_between_stamp_and_capture_survives_refresh_or_stop(self):
        move = phone_status._move
        for stopping in (False, True):
            session = self.create()
            path = session.path
            editor = self.home / "editor"
            editor.touch(mode=0o600)
            editor.write_text("editor replacement")
            original = editor.stat()

            def save(folder, source, destination):
                if source == "status.txt":
                    editor.replace(path)
                move(folder, source, destination)

            def wait(delay):
                if stopping:
                    session.stop.set()

            with self.subTest(stopping=stopping), patch.object(phone_status, "_move", save), \
                    self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
                self.watch(wait, session)
            self.assertTrue(os.path.samestat(path.stat(), original))
            self.assertEqual(path.read_text(), "editor replacement")

    def test_competing_publication_and_recovery_never_clobber_either_edit(self):
        move = phone_status._move
        for changed in (False, True):
            session = self.create()
            path = session.path

            def save(folder, source, destination):
                if source == "status.txt":
                    if changed:
                        # Same inode, length and mtime. Only the bytes differ after rename.
                        old = path.stat()
                        path.write_bytes(b"x" * old.st_size)
                        os.utime(path, ns=(old.st_atime_ns, old.st_mtime_ns))
                    move(folder, source, destination)
                    path.write_text("later save")
                else:
                    move(folder, source, destination)

            with self.subTest(changed=changed), patch.object(phone_status, "_move", save), \
                    self.assertRaisesRegex(ValueError, "phone_status_unavailable"):
                self.watch(lambda _: None, session)
            self.assertEqual(path.read_text(), "later save")
            saved = list(path.parent.glob("saved-*.txt"))
            self.assertEqual(len(saved), int(changed))
            if changed:
                self.assertEqual(set(saved[0].read_bytes()), {ord("x")})
            self.assertFalse(list(path.parent.glob("new-*.txt")))

    def test_changed_bytes_at_initial_publication_are_never_announced_or_removed(self):
        move = phone_status._move

        def alter(folder, source, destination):
            move(folder, source, destination)
            old = self.path.stat()
            self.path.write_bytes(b"y" * old.st_size)
            os.utime(self.path, ns=(old.st_atime_ns, old.st_mtime_ns))

        with patch.object(phone_status, "_move", alter), self.assertRaises(ValueError):
            self.watch(AssertionError)
        self.ready.assert_not_called()
        self.assertEqual(set(self.path.read_bytes()), {ord("y")})

    def test_report_does_not_copy_free_text_or_unbounded_rows(self):
        item = dict(kind="delayed", request=3, minutes=35, action="private", name="private")
        report = dict(teams=[dict(remaining=42)], rows=[item] * 12, total=14)
        text = phone_status._text(report, self.deadline - 1, self.deadline).decode()
        self.assertEqual(text.count("Delayed / request 3"), 12)
        self.assertIn("2 more.", text)
        self.assertIn("minutes 35", text)
        self.assertIn("Lead wait limit", text)
        self.assertNotIn("private", text)
        report["rows"].append(item)
        with self.assertRaises(ValueError):
            phone_status._text(report, self.deadline - 1, self.deadline)


if __name__ == "__main__":
    unittest.main()
