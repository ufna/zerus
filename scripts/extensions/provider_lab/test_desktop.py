"""Private desktop registry, exact approvals and real isolated display requests."""

from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if os.name == "posix":
    if __package__:
        from . import desktop
    else:
        import desktop


ISOLATED = (sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1"
            or sys.platform == "darwin" and os.environ.get("ZERUS_LAB_MAC") == "1")
MANIFEST = {"id": "test.counter", "name": "Counter", "api": "provider.view/1"}
PAGE = dict(provider="test.counter", surface="page", selection=None)
TAB = dict(PAGE, surface="tab", selection="1" * 32)
COUNTER = '''
from contextlib import closing
import sqlite3
API = {"view": 1, "command": 1, "outcome": 1}

def view(path, event):
    assert set(event) == {"surface", "selection"}
    with closing(sqlite3.connect(path)) as db:
        db.execute("CREATE TABLE IF NOT EXISTS edits(id TEXT PRIMARY KEY)")
        count = db.execute("SELECT COUNT(*) FROM edits").fetchone()[0]
    return {"title": "Count", "revision": 1 + count, "rows": [],
            "actions": [{"id": "count", "label": "Count"}]}

def command(path, event):
    assert set(event) == {"surface", "selection", "revision", "id", "request"}
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("INSERT INTO edits VALUES(?)", (event["request"],))
    return {"status": "applied"}

def outcome(path, event):
    assert set(event) == {"request"}
    with closing(sqlite3.connect(path)) as db:
        found = db.execute("SELECT 1 FROM edits WHERE id=?", (event["request"],)).fetchone()
    return {"status": "applied" if found else "absent"}
'''
NOTE = '''
API = {"view": 1, "command": 1}

def view(path, event):
    data = path / "note"
    return {"title": data.read_text() if data.exists() else "Empty",
            "revision": 1 + int(data.exists()), "rows": [],
            "actions": [{"id": "save", "label": "Save", "input": "Note"}]}

def command(path, event):
    path.mkdir(exist_ok=True)
    (path / "note").write_text(event["value"])
    return {"status": "applied"}
'''


def source(body=COUNTER, **changes):
    return "# zerus-provider: " + json.dumps(dict(MANIFEST, **changes)) + "\n" + body


@unittest.skipUnless(os.name == "posix", "private Unix registry")
class DesktopTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name).resolve()
        self.root = self.folder / "tools"
        self.path = self.root / "registry.db"

    def request(self, op, **args):
        return desktop.dispatch(self.root, dict(op=op, **args))

    def change(self, op, record, **overrides):
        args = dict(id=record["id"], generation=record["generation"])
        if op == "enable":
            args["digest"] = record["digest"]
        args.update(overrides)
        return self.request(op, **args)["providers"]

    def add(self, program=None):
        rows = self.request("add", source=program or source())["providers"]
        return next(r for r in rows if not r["enabled"])

    def enable(self, row):
        return next(r for r in self.change("enable", row) if r["id"] == row["id"])

    def display(self, op, route=PAGE, **args):
        return self.request("display", request=dict(route, op=op, **args))

    def fails(self, kind):
        return self.assertRaisesRegex(desktop.Failure, "^" + kind + "$")

    def exchange(self, raw):
        # Match the desktop's embedded source list. No simulator or SDK imports.
        with tempfile.TemporaryDirectory(dir=self.folder) as kit:
            package = Path(kit) / "provider_lab"
            package.mkdir()
            (package / "__init__.py").touch()
            files = ["desktop.py", "views.py", "channel.py", "protocol.py"]
            if sys.platform == "darwin":
                files.append("mac_worker.py")
            for name in files:
                shutil.copyfile(Path(__file__).with_name(name), package / name)
            command = [sys.executable, "-ISB", "-c",
                       "import sys; sys.path.insert(0,sys.argv.pop(1)); from provider_lab.desktop import main; main()",
                       kit, str(self.root)]
            reply = subprocess.run(command, input=raw, check=True, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, env={"TMPDIR": kit}, cwd=kit, timeout=14)
            self.assertEqual(reply.stderr, b"")
            return json.loads(reply.stdout)

    def test_strict_envelope_and_inert_manifest(self):
        self.assertEqual(self.exchange(b'{"op":"list"}'), {"ok": {"providers": []}})
        self.assertFalse(self.root.exists())
        for data in (b'{"op":"list","op":"list"}', b'{"op":"list"} {}', b'[]', b'\xff',
                     b'{"op":"list","args":1}', b'{"op":"list"}'.ljust(desktop.MAX_INPUT + 1)):
            self.assertEqual(self.exchange(data), {"error": "invalid"})
        program = source('raise RuntimeError("never import on add or list")', name="Пример")
        reply = self.exchange(json.dumps(dict(op="add", source=program)).encode())
        row = reply["ok"]["providers"][0]
        self.assertEqual(set(row), {"id", "generation", "name", "digest", "enabled"})
        self.assertEqual(row["name"], "Пример")
        self.assertEqual(row["digest"], sha256(program.encode()).hexdigest())
        self.assertFalse(row["enabled"])
        self.assertRegex(row["generation"], "^[0-9a-f]{32}$")
        self.assertEqual(self.display("list", {}), {"providers": []})
        with self.fails("unavailable"):
            self.display("view")
        with patch.object(desktop.channel, "Worker") as worker:
            self.assertEqual(self.request("list"), reply["ok"])
            with self.fails("duplicate"):
                self.add(program)
            worker.assert_not_called()

    def test_no_extra_metadata_duplicate_keys_spoofing_or_non_utf8_code(self):
        bad = [
            None, "", " " + source(), "\n" + source(), source("if"), source("return 3"),
            source("# coding: latin1\n"), source("x = 1\x00"), source(api="provider.view/2"),
            source(rights=[]), source().replace('{"id":', '{"id":"other.item","id":'),
            source(id="bad"), source(id="../a.b"), source(id="a.b.c"), source(id="a." + "b" * 63),
            source(id="A.b"), source(name="item "), source(name=""), source(name="Name\u202e"),
            source(name="A\x00B"), source(name="Hidden\u200b"), source(name="a" * 65),
            source("#" + "é" * 32768),
        ]
        for value in bad:
            with self.subTest(sample=str(value)[:100]), self.fails("invalid"):
                self.request("add", source=value)
        self.assertFalse(self.root.exists())
        exact = source("#", name="a" * 64).ljust(65536)
        self.add(exact)
        with self.fails("invalid"):
            self.add(exact + "x")

    def test_approval_is_bound_to_exact_digest_generation_and_action(self):
        one = self.add()
        with self.fails("duplicate"):
            self.add(source(NOTE))
        for index in range(3):
            self.request("add", source=source(id=f"test.extra{index}"))
        with self.fails("limit"):
            self.request("add", source=source(id="test.extra4"))
        with self.fails("invalid"):
            self.request("enable", id=one["id"], generation=one["generation"])
        with patch.object(desktop.Registry, "_run") as run:
            with self.fails("stale"):
                self.change("enable", one, digest="0" * 64)
            self.assertEqual(self.display("list", {}), {"providers": []})
            run.assert_not_called()
            on = self.enable(one)
            run.assert_called_once()
            self.assertTrue(run.call_args.kwargs["preview"])
            self.assertEqual(self.display("groups", {"provider": "test.counter"}), {"status": "unsupported"})
            run.assert_called_once()
        self.assertNotEqual(one["generation"], on["generation"])
        for op in ("enable", "disable", "remove"):
            with self.fails("stale"):
                self.change(op, one)
        off = self.change("disable", on)[0]
        self.assertNotEqual(off["generation"], on["generation"])
        self.change("remove", off)
        new = self.add()
        self.assertNotEqual(new["generation"], one["generation"])
        with self.fails("stale"):
            self.enable(one)

    def test_damaged_source_and_unsafe_storage_refuse_without_running_any_guest(self):
        self.add()
        self.assertEqual(self.root.stat().st_mode & 0o777, 0o700)
        self.assertEqual(self.path.stat().st_mode & 0o777, 0o600)
        self.root.chmod(0o755)
        with self.fails("store"):
            self.request("list")
        self.root.chmod(0o700)
        link = self.folder / "link"
        link.symlink_to(self.root)
        with self.assertRaises(OSError):
            desktop.dispatch(link, {"op": "list"})
        journal = self.root / "registry.db-journal"
        journal.symlink_to(self.path)
        with self.fails("store"):
            self.request("list")
        journal.unlink()
        os.link(self.path, self.folder / "copy")
        with self.fails("store"):
            self.request("list")
        (self.folder / "copy").unlink()
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("UPDATE providers SET program=?", (source(NOTE).encode(),))
        with patch.object(desktop.channel, "Worker") as worker, self.fails("store"):
            self.display("view")
        worker.assert_not_called()

    def test_busy_or_damaged_registry_never_replaces_the_original_ledger(self):
        row = self.add()
        remove = dict(op="remove", id=row["id"], generation=row["generation"])
        with desktop._store(self.root, False):
            self.assertEqual(self.exchange(json.dumps(remove).encode()), {"error": "busy"})
        self.assertEqual(self.request("list"), {"providers": [row]})
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("DROP TABLE view_tickets")
        self.assertEqual(self.exchange(b'{"op":"list"}'), {"error": "store"})
        with closing(sqlite3.connect(self.path)) as db:
            self.assertFalse(db.execute("SELECT 1 FROM sqlite_master WHERE name='view_tickets'").fetchone())

    def test_quota_and_path_checks_reject_the_entire_checkpoint(self):
        self.root.mkdir()
        target = self.folder / "private"
        target.write_bytes(b"untouched")
        bad = self.root / "entry"
        for make in (lambda: bad.symlink_to(target), lambda: os.link(target, bad), lambda: os.mkfifo(bad)):
            make()
            with self.fails("store"):
                desktop._snapshot(self.root)
            bad.unlink()
        for name in ("", ".", "../private", "a/../private", "/private"):
            with self.fails("store"):
                desktop._restore(self.root, {name: b"bad"})
        self.assertEqual(target.read_bytes(), b"untouched")
        with bad.open("wb") as stream:
            stream.truncate(desktop.MAX_STATE + 1)
        with self.fails("limit"):
            desktop._snapshot(self.root)
        bad.unlink()
        for n in range(desktop.MAX_ENTRIES + 1):
            (self.root / str(n)).touch()
        with self.fails("limit"):
            desktop._snapshot(self.root)

    def test_probe_never_opens_registry_or_falls_back_to_portable_execution(self):
        with patch.object(desktop.sys, "version_info", (3, 8, 18)), self.fails("unavailable"):
            self.request("probe")
        with patch.object(desktop.channel, "_command", side_effect=desktop.channel.ProtocolError) as launch:
            with self.fails("unavailable"):
                self.request("probe")
        launch.assert_called_once()
        self.assertIs(launch.call_args.args[2], True)
        self.assertIs(launch.call_args.kwargs["desktop"], True)
        self.assertFalse(self.root.exists())

    def test_delayed_outcome_starts_its_own_receipt_window(self):
        def respond(program, files, method, event):
            if method == "view":
                return {"revision": 1, "title": "Count", "rows": [],
                        "actions": [{"id": "count", "label": "Count"}]}, files
            return {"status": "unknown" if method == "command" else "applied"}, files

        with patch.object(desktop._Program, "invoke", side_effect=respond):
            self.enable(self.add())
            token = self.display("view")["token"]
            self.assertEqual(self.display("command", token=token, id="count"), {"status": "unknown"})
            for _ in range(260):
                self.display("view")
            self.assertEqual(self.display("outcome", token=token), {"status": "applied"})
        with patch.object(desktop._Program, "invoke") as worker:
            self.assertEqual(self.display("outcome", token=token), {"status": "applied"})
            worker.assert_not_called()
        with closing(sqlite3.connect(self.path)) as db:
            count = db.execute("SELECT COUNT(*) FROM view_tickets WHERE status IS NOT NULL").fetchone()[0]
            self.assertEqual(count, 256)

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_bundled_display_accepts_only_the_offered_document(self):
        program = source(r'''
API = {"view": 1, "command": 1, "input.document": 1}
def view(path, event):
    return dict(title="Note", revision=1, rows=[], actions=[
        dict(id="save", label="Save", input="Text", document=dict(maxBytes=65536))])
def command(path, event):
    assert event["document"] == '\t"\r\n' * 16384
    assert event["features"] == ["input.document/1"]
    return dict(status="applied")
''')
        self.enable(self.add(program))
        token = self.display("view")["token"]
        request = dict(PAGE, op="command", token=token, id="save")

        def display(**fields):
            payload = dict(op="display", request=dict(request, **fields))
            return self.exchange(json.dumps(payload, ensure_ascii=False).encode())

        text = '\t"\r\n' * 16384
        for bad in (dict(value=text), dict(document=text + "x"), dict(document=text, value="note"),
                    dict(document=text, documentMax="65536"), dict(document=text, op="outcome")):
            self.assertEqual(display(**bad), {"error": "invalid"})
        self.assertEqual(display(document=text), {"ok": {"status": "applied"}})
        self.assertEqual(display(document=text), {"ok": {"status": "stale"}})
        self.assertEqual(self.display("outcome", token=token), {"status": "applied"})

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_enable_requires_a_working_page_and_only_valid_replies_can_save_state(self):
        for program in (source(""), source("API = {}"), source(NOTE.replace('"rows": []', '"rows": 1'))):
            row = self.add(program)
            with self.fails("invalid"):
                self.enable(row)
            self.assertEqual(self.request("list")["providers"], [row])
            self.change("remove", row)

        def saved():
            with closing(sqlite3.connect(self.path)) as db:
                return db.execute("SELECT body FROM checkpoint").fetchall()

        self.enable(self.add(source("""
API = {"view": 1, "command": 1}

def view(path, event):
    path.write_text(event["surface"])
    return {"title": "Invalid output", "revision": int(event["surface"] == "page"),
            "rows": [], "actions": [{"id": "test", "label": "Test"}]}

def command(path, event):
    path.write_text("invalid")
    return {"status": "unrecognized"}
""")))
        self.assertEqual(saved(), [])
        with self.assertRaises(desktop.channel.ProtocolError):
            self.display("view", TAB)
        self.assertEqual(saved(), [])
        token = self.display("view")["token"]
        self.assertEqual(saved(), [(b"page",)])
        with self.assertRaises(desktop.channel.ProtocolError):
            self.display("command", token=token, id="test")
        self.assertEqual(saved(), [(b"page",)])

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_failed_worker_teardown_discards_reply_and_checkpoint(self):
        program = NOTE.replace('return {"status": "applied"}', '''import atexit, os
    atexit.register(os._exit, 9)
    return {"status": "applied"}''')
        self.enable(self.add(source(program)))
        token = self.display("view")["token"]
        with self.fails("unavailable"):
            self.display("command", token=token, id="save", value="Discard this")
        self.assertEqual(self.display("outcome", token=token), {"status": "refused"})
        self.assertEqual(self.display("view")["view"]["title"], "Empty")

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_interrupted_publication_without_an_outcome_method(self):
        # Exit the actual helper without unwinding the connection. In the
        # middle case SQLite must roll back a completed checkpoint write.
        interrupt = """
import os, sys
sys.path.insert(0, sys.argv[1])
from provider_lab import desktop
phase = sys.argv.pop()
sys.argv.pop(1)
write = desktop.Registry._checkpoint
def checkpoint(*args):
    if phase == "before":
        os._exit(42)
    write(*args)
    if phase == "inside":
        os._exit(42)
desktop.Registry._checkpoint = checkpoint
if phase == "after":
    desktop.views.Views._finish = lambda *args: os._exit(42)
desktop.main()
"""
        for phase in ("before", "inside", "after"):
            with self.subTest(phase=phase), tempfile.TemporaryDirectory(dir=self.folder) as scratch:
                row = self.enable(self.add(source(NOTE)))
                token = self.display("view")["token"]
                command = dict(PAGE, op="command", token=token, id="save", value="Original")
                request = json.dumps(dict(op="display", request=command)).encode()
                run = subprocess.run([sys.executable, "-ISB", "-c", interrupt,
                                      str(Path(desktop.__file__).resolve().parent.parent), str(self.root), phase],
                                     env={"TMPDIR": scratch}, input=request, capture_output=True, timeout=14)
                self.assertEqual(run.returncode, 42, run.stderr)
                status = "applied" if phase == "after" else "refused"
                self.assertEqual(self.display("outcome", token=token), {"status": status})
                self.assertEqual(self.request("display", request=command), {"status": "stale"})
                fresh = self.display("view")
                self.assertNotIn("unresolved", fresh)
                self.assertEqual(fresh["view"]["title"], "Original" if phase == "after" else "Empty")
                self.assertEqual(self.display("command", token=fresh["token"], id="save", value="Next"),
                                 {"status": "applied"})
                self.assertEqual(self.display("view")["view"]["title"], "Next")
                self.change("remove", row)

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_explicit_unknown_without_an_outcome_method_stays_unknown(self):
        self.enable(self.add(source(NOTE.replace('"applied"', '"unknown"'))))
        token = self.display("view")["token"]
        self.assertEqual(self.display("command", token=token, id="save", value="Pending"), {"status": "unknown"})
        self.assertEqual(self.display("outcome", token=token), {"status": "unknown"})
        fresh = self.display("view")
        self.assertEqual(fresh["unresolved"]["token"], token)
        self.assertEqual(fresh["view"]["title"], "Pending")
        self.assertEqual(self.display("command", token=fresh["token"], id="save", value="Next"),
                         {"status": "stale"})

    @unittest.skipUnless(ISOLATED, "opt-in isolated desktop workers")
    def test_two_independent_modules_and_a_pending_command_survive_reopen(self):
        self.assertEqual(self.exchange(b'{"op":"probe"}'), {"ok": True})
        self.assertFalse(self.root.exists())
        pending = COUNTER.replace('return {"status": "applied"}', 'return {"status": "unknown"}')
        counter = self.enable(self.add(source(pending)))
        note = self.enable(self.add(source(NOTE, id="test.note", name="Notes")))
        self.assertEqual(self.display("list", {}), {"providers": ["test.counter", "test.note"]})
        note_page = dict(PAGE, provider=note["id"])
        note_token = self.display("view", note_page)["token"]
        self.assertEqual(self.display("command", note_page, token=note_token, id="save", value="Private"),
                         {"status": "applied"})
        self.assertEqual(self.display("view", note_page)["view"]["title"], "Private")
        with self.assertRaises(desktop.channel.ProtocolError):
            self.display("view", dict(TAB, selection="member." + "0" * 32))
        old = self.display("view")["token"]
        token = self.display("view", TAB)["token"]
        self.assertEqual(self.display("command", token=token, id="count"), {"status": "stale"})
        self.assertEqual(self.display("command", TAB, token=token, id="count"), {"status": "unknown"})
        disabled = self.change("disable", counter)[0]
        with self.fails("unavailable"):
            self.display("outcome", TAB, token=token)
        counter = self.enable(disabled)
        self.assertEqual(self.display("command", token=old, id="count"), {"status": "stale"})
        self.assertEqual(self.display("command", TAB, token=token, id="count"), {"status": "stale"})
        view = self.display("view")
        self.assertEqual(view["view"]["revision"], 2)
        self.assertEqual(view["unresolved"]["token"], token)
        self.assertEqual(self.display("command", token=view["token"], id="count"), {"status": "stale"})
        self.assertEqual(self.display("outcome", note_page, token=token), {"status": "unknown"})
        self.assertEqual(self.display("outcome", TAB, token=token), {"status": "applied"})
        self.assertNotIn("unresolved", self.display("view"))
        self.change("remove", counter)
        self.enable(self.add())
        self.assertEqual(self.display("view")["view"]["revision"], 1)
        self.assertEqual(self.display("outcome", TAB, token=token), {"status": "unknown"})
        self.assertEqual(self.display("view", note_page)["view"]["title"], "Private")


if __name__ == "__main__":
    unittest.main()
