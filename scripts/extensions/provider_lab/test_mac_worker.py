"""Desktop channel checks on disposable files. Use /usr/bin/python3 on Mac."""

from contextlib import closing
from hashlib import sha256
import os
from pathlib import Path
import signal
import socket
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import channel, mac_worker, views
else:
    import channel
    import mac_worker
    import views


MAC = sys.platform == "darwin" and os.environ.get("ZERUS_LAB_MAC") == "1"
LINUX = sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1"
TIDE = Path(__file__).with_name("tide.py")
RELAY = Path(__file__).resolve().parents[3] / "examples/relay/relay.py"


class DesktopWorkerTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.state = self.root / ('state "one" (=)' if MAC else "state")

    def active(self, token):
        if token == "reviewed":
            return {"digest": self.digest}

    def worker(self, program, *, isolate=True, desktop=True, read_only=False):
        self.digest = sha256(program.read_bytes()).hexdigest()
        return channel.Worker(self, self.root, "reviewed", program, isolate, state_dir=self.state,
                              desktop=desktop, read_only=read_only)

    def test_requires_explicit_desktop_isolation_and_available_runtime(self):
        with patch.object(channel.sys, "platform", "darwin"), \
                patch.object(mac_worker, "SANDBOX", self.root / "missing"), \
                patch.object(channel.subprocess, "Popen") as spawn:
            for options in ({}, {"isolate": False}, {"read_only": True}, {"desktop": False}):
                with self.subTest(options=options), self.assertRaises(channel.ProtocolError):
                    self.worker(TIDE, **options)
            self.desktop_limits = True
            for options in ({}, {"isolate": False}, {"read_only": True}):
                with self.subTest(limited=options), self.assertRaises(channel.ProtocolError):
                    self.worker(TIDE, desktop=False, **options)
            spawn.assert_not_called()
        with patch.object(mac_worker.sys, "base_prefix", str(self.root)):
            self.assertIsNone(mac_worker.command(self.root, self.state))
            self.assertIsNone(mac_worker.command(self.root, self.state, read_only=True))

    @unittest.skipUnless(MAC or LINUX, "opt-in isolated desktop workers")
    def test_limited_session_and_read_only_groups_share_private_state(self):
        program = self.root / "session.py"
        program.write_text("""
import errno, os, resource, sys
from pathlib import Path
API = {"groups": 1}
assert "--limited" in sys.argv
assert "HOME" not in os.environ and "HOST_PRIVATE" not in os.environ
assert resource.getrlimit(resource.RLIMIT_CPU) == (2, 2)

def denied(path, flags):
    try:
        fd = os.open(path, flags, 0o600)
    except OSError as error:
        assert error.errno in (errno.EROFS, errno.EPERM, errno.EACCES)
        return
    os.close(fd)
    raise AssertionError("writable group state")

if Path("checkpoint").is_file():
    denied("new", os.O_WRONLY | os.O_CREAT | os.O_EXCL)

def native_step(path, call):
    reply = call({"op": "targets"})
    path.write_text(reply["handle"])
    return {"saved": True}

def groups(path, event):
    denied(path, os.O_WRONLY)
    denied("new", os.O_WRONLY | os.O_CREAT | os.O_EXCL)
    return {"handle": path.read_text()}
""")
        self.desktop_limits = True
        requests = []

        def connect(token):
            self.assertEqual(token, "reviewed")
            return lambda req: requests.append(req) or {"handle": "synthetic"}

        with patch.dict(os.environ, HOME=str(self.root), HOST_PRIVATE="yes"), \
                patch.object(self, "connect", connect, create=True):
            with closing(self.worker(program, desktop=False)) as child:
                self.assertEqual(child.step(self, [], native=True), {"saved": True})
            with closing(self.worker(program, desktop=False, read_only=True)) as child:
                self.assertEqual(child.invoke(self, "groups", {}), {"handle": "synthetic"})
        self.assertEqual(requests, [{"op": "targets"}])
        self.assertEqual(list(self.state.iterdir()), [self.state / "checkpoint"])
        self.assertEqual((self.state / "checkpoint").read_text(), "synthetic")

    @unittest.skipUnless(MAC, "opt-in macOS sandbox")
    def test_wrong_state_profile_refuses_group_import(self):
        self.desktop_limits = True
        program = self.root / "probe.py"
        program.write_text("from pathlib import Path\nPath('loaded').touch()\n")
        with patch.object(mac_worker, "READ_ONLY_PROFILE", mac_worker.PROFILE), \
                closing(self.worker(program, desktop=False, read_only=True)) as child, \
                self.assertRaises((EOFError, OSError)):
            child.invoke(self, "groups", {})
        self.assertEqual(list(self.state.iterdir()), [])

    @unittest.skipUnless(MAC or LINUX, "opt-in isolated desktop workers")
    def test_only_display_methods_on_both_ends(self):
        for method in ("step", "native", "notify", "migrate", "groups"):
            with self.subTest(method=method), closing(self.worker(TIDE)) as child:
                with self.assertRaises(channel.ProtocolError):
                    if method in ("step", "native"):
                        child.step(self, [], native=method == "native")
                    else:
                        child.invoke(self, method, {})
        with closing(self.worker(TIDE)) as child:
            child.pipe.settimeout(channel.SECONDS)
            channel._send(child.pipe, {"step": "test", "contract": "session/1"})
            with self.assertRaises(EOFError):
                channel._receive(child.pipe)

    @unittest.skipUnless(MAC or LINUX, "opt-in isolated desktop workers")
    def test_cpu_limit_stops_a_busy_module_before_the_host_timeout(self):
        program = self.root / "busy.py"
        program.write_text("from pathlib import Path\nPath('entered').touch()\nwhile True: pass\n")
        with closing(self.worker(program)) as child:
            status = child.process.wait(timeout=channel.SECONDS)
        self.assertTrue((self.state / "entered").is_file())
        # Bubblewrap forwards a signal as 128 + its number.
        self.assertIn(status, (-signal.SIGKILL, -signal.SIGXCPU, 128 + signal.SIGKILL, 128 + signal.SIGXCPU))

    @unittest.skipUnless(MAC, "opt-in macOS sandbox")
    def test_sleeping_module_exits_without_a_live_parent_channel(self):
        program = self.root / "sleep.py"
        program.write_text("import time\ntime.sleep(30)\n")
        old = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGALRM})
        try:
            worker = self.worker(program)
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, old)
        with closing(worker) as child:
            child.pipe.close()
            self.assertEqual(child.process.wait(timeout=channel.SECONDS + 4), -signal.SIGALRM)

    @unittest.skipUnless(LINUX, "opt-in Linux mounts")
    def test_linux_worker_cannot_fork_and_has_an_address_space_limit(self):
        program = self.root / "limits.py"
        program.write_text("""
import os, resource
API = {"view": 1}
def view(path, event):
    try:
        pid = os.fork()
    except BlockingIOError:
        return {"memory": resource.getrlimit(resource.RLIMIT_AS),
                "core": resource.getrlimit(resource.RLIMIT_CORE)}
    if pid == 0:
        os._exit(1)
    os.waitpid(pid, 0)
    raise AssertionError("unexpected fork")
""")
        with closing(self.worker(program)) as child:
            self.assertEqual(child.invoke(self, "view", {}),
                             {"memory": [channel.DESKTOP_MEMORY_LIMIT] * 2, "core": [0, 0]})

    @unittest.skipUnless(MAC or LINUX, "opt-in isolated desktop workers")
    def test_json_and_sqlite_views_commands_and_receipts_after_restart(self):
        page = {"surface": "page", "selection": None}
        key = "a" * 32
        applied = {"status": "applied"}
        for program in (TIDE, RELAY):
            self.state = self.root / program.stem
            with self.subTest(program=program.name), closing(self.worker(program)) as child:
                view = child.invoke(self, "view", page)
                views.validate(view)
                event = dict(page, request=key, revision=view["revision"], id="next")
                self.assertEqual(child.invoke(self, "command", event), applied)
            with closing(self.worker(program)) as child:
                changed = child.invoke(self, "view", page)
                views.validate(changed)
                self.assertGreater(changed["revision"], view["revision"])
                self.assertNotEqual(view["rows"], changed["rows"])
                self.assertEqual(child.invoke(self, "outcome", {"request": key}), applied)

    @unittest.skipUnless(MAC, "opt-in macOS sandbox")
    def test_missing_enforcement_refuses_import(self):
        program = self.root / "probe.py"
        program.write_text("from pathlib import Path\nPath('loaded').touch()\n")
        with patch.object(mac_worker, "PROFILE", "(version 1)(allow default)"), \
                closing(self.worker(program)) as child, self.assertRaises((EOFError, OSError)):
            child.invoke(self, "view", {})
        self.assertFalse((self.state / "loaded").exists())

    @unittest.skipUnless(MAC, "opt-in macOS sandbox")
    def test_access_limited_to_staged_kit_and_private_state(self):
        home = self.root / "test-home"
        home.mkdir()
        protected = home / "marker"
        protected.write_text("synthetic")
        sibling = self.root / "sibling"
        sibling.mkdir()
        (sibling / "checkpoint").write_text("private")
        self.state.mkdir(mode=0o700)
        (self.state / "link").symlink_to(protected)
        program = self.root / "probe.py"
        program.write_text("""
import os, resource, socket, subprocess, sys
from pathlib import Path
API = {"view": 1}

def denied(operation):
    try:
        operation()
    except PermissionError:
        return
    raise AssertionError("unexpected grant")

def view(path, event):
    assert "HOME" not in os.environ and "HOST_PRIVATE" not in os.environ
    assert sorted(p.name for p in Path(__file__).parent.iterdir()) == ["channel.py", "fixture.py"]
    denied(lambda: Path(__file__).write_text("change"))
    denied(lambda: Path("../test-home/marker").read_bytes())
    denied(lambda: Path("link").write_bytes(b"change"))
    denied(lambda: Path("../sibling/checkpoint").read_bytes())
    denied(lambda: Path("../sibling/new").touch())
    denied(lambda: socket.create_connection(("127.0.0.1", event["port"]), timeout=1))
    denied(lambda: subprocess.run(["/usr/bin/true"]))
    args = [sys.executable, "-ISB", "-c", "pass"]
    denied(lambda: os.posix_spawn(sys.executable, args, {}))
    path.write_text("saved")
    return {"text": path.read_text(), "limits": resource.getrlimit(resource.RLIMIT_FSIZE)}
""")
        with socket.socket() as listener, patch.dict(os.environ, HOME=str(home), HOST_PRIVATE="yes"):
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            self.desktop_limits = True
            for desktop in (True, False):
                with self.subTest(desktop=desktop), closing(self.worker(program, desktop=desktop)) as child:
                    report = child.invoke(self, "view", {"port": listener.getsockname()[1]})
                    self.assertEqual(report, {"text": "saved", "limits": [channel.DESKTOP_FILE_LIMIT] * 2})
        self.assertEqual((self.state / "checkpoint").read_text(), "saved")
        self.assertEqual(protected.read_text(), "synthetic")
        self.assertFalse((sibling / "new").exists())
