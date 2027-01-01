"""Private process channel checks for trusted, disposable fixtures."""

from hashlib import sha256
import os
from pathlib import Path
import socket
import tempfile
import time
import unittest
from unittest.mock import patch

if __package__:
    from . import channel, lab, trial
else:
    import channel
    import lab
    import trial


class FramingTests(unittest.TestCase):
    def setUp(self):
        self.parent, self.child = socket.socketpair()
        self.addCleanup(self.parent.close)
        self.addCleanup(self.child.close)
        fixed = patch.object(channel.secrets, "token_hex", return_value="tick")
        fixed.start()
        self.addCleanup(fixed.stop)

    def test_incomplete_oversize_and_invalid_json(self):
        for raw in (b"", b"\x00", b"\x00\x00\x00\x03{}", b"\x00" * 4,
                    (channel.MAX_BYTES + 1).to_bytes(4, "big")):
            with self.subTest(raw=raw):
                a, b = socket.socketpair()
                with a, b:
                    b.sendall(raw)
                    b.shutdown(socket.SHUT_WR)
                    with self.assertRaises((EOFError, channel.ProtocolError)):
                        channel._receive(a, time.monotonic() + 1)
        for raw in (b"{", b'{"a":1,"a":2}', b"[]", b"\xff", b'{"value":NaN}'):
            self.child.sendall(len(raw).to_bytes(4, "big") + raw)
            with self.assertRaises(channel.ProtocolError):
                channel._receive(self.parent)

    def test_wrong_step_or_unexpected_identity_never_dispatches(self):
        for obj in ({"step": "old", "call": {}},
                    {"step": "tick", "call": {}, "generation": "other"},
                    {"step": "tick", "call": {}, "done": {}}):
            channel._send(self.child, obj)
            with self.assertRaises(channel.ProtocolError):
                channel._step(self.parent, self.fail, [])

    def test_one_effect_and_bounded_reads(self):
        for op, allowed in (("send", 1), ("targets", channel.MAX_CALLS)):
            accepted = []
            for _ in range(allowed + 1):
                channel._send(self.child, {"step": "tick", "call": {"op": op}})
            with self.assertRaises(channel.ProtocolError):
                channel._step(self.parent, lambda obj: accepted.append(obj) or {}, [])
            self.assertEqual(len(accepted), allowed)

    def test_total_deadline(self):
        self.child.sendall(b"\x00")
        with self.assertRaises((TimeoutError, socket.timeout)):
            channel._receive(self.parent, time.monotonic() + 0.02)

    def test_large_request_reader_keeps_the_ordinary_frame_budget(self):
        body = dict(op="command", provider="example.reader", surface="page", selection=None,
                    id="read", token="0" * 32)
        document = "x" * channel.MAX_BYTES
        request = dict(body, document=document)
        # This test sends and receives on one thread. Keep each write below
        # the 8192-byte macOS socket buffer and fail promptly if that changes.
        self.child.settimeout(1)
        for invalid in (dict(body, value=document), dict(request, op="view"),
                        dict(request, surface="tab"), dict(request, document=document + "\x1b"),
                        dict(request, id=document, document="x"), dict(request, filename="name")):
            channel._send(self.child, invalid, channel.COMMAND_BYTES)
            with self.assertRaises(channel.ProtocolError):
                channel._receive(self.parent, command_limit=channel.display_limit)
        channel._send(self.child, request, channel.COMMAND_BYTES)
        self.assertEqual(channel._receive(self.parent, command_limit=channel.display_limit), request)
        self.child.sendall((channel.COMMAND_BYTES + 1).to_bytes(4, "big"))
        with self.assertRaises(channel.ProtocolError):
            channel._receive(self.parent, command_limit=channel.display_limit)
        self.child.sendall(channel.COMMAND_BYTES.to_bytes(4, "big") + b"{")
        with self.assertRaises((TimeoutError, socket.timeout)):
            channel._receive(self.parent, time.monotonic() + 0.02, command_limit=channel.display_limit)


class WorkerTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.host = lab.Lab(self.root / "host.db")
        self.addCleanup(self.host.close)
        self.fixture = Path(__file__).with_name("tide.py")
        self.gen = self.trust("one.sample", self.fixture)

    def trust(self, package, fixture):
        return self.host.trust(lab.Review(package, sha256(fixture.read_bytes()).hexdigest(),
                                          "orchard", (("west", "a"), ("east", "b")),
                                          tuple(lab.VERSIONS), 2, 20))

    def worker(self, generation, fixture, isolate=False):
        worker = channel.Worker(self.host, self.root, generation, fixture, isolate)
        self.addCleanup(worker.close)
        return worker

    def test_pin_checked_before_spawn_then_code_is_fixed(self):
        copy = self.root / "copy.py"
        copy.write_bytes(self.fixture.read_bytes())
        worker = self.worker(self.gen, copy)
        copy.write_text("raise RuntimeError('changed')")
        with self.assertRaises(channel.ProtocolError):
            self.worker(self.gen, copy)
        self.assertEqual(worker.step(self.host, [])["status"], "running")
        self.host.revoke(self.gen)
        with self.assertRaises(channel.ProtocolError):
            worker.step(self.host, [])
        self.assertIsNotNone(worker.process.poll())
        with self.assertRaises(channel.ProtocolError):
            self.worker(self.gen, self.fixture)

    def test_unavailable_confinement_never_falls_back(self):
        with patch.object(channel.sys, "platform", "unsupported"):
            with self.assertRaises(channel.ProtocolError):
                self.worker(self.gen, self.fixture, isolate=True)

    def test_activity_is_negotiated_only_for_native_send_receipts(self):
        body = dict(op="send", id="job", session="a"*32, text="hello")
        query = dict(op="receipt", request=body)
        program = self.root / "sample.py"
        for i, version in enumerate((None, True, 2, 1)):
            program.write_text(f"""
API = {{"session.activity": {version!r}}}
def step(path, call):
    return call({query!r})
native_step = step
""")
            generation = self.trust(f"demo.sample{i}", program)
            worker = self.worker(generation, program)
            with patch.object(self.host, "connect", return_value=lambda request: request):
                self.assertEqual(worker.step(self.host, []), query)
                expected = dict(query, activity=1) if type(version) is int and version == 1 else query
                self.assertEqual(worker.step(self.host, [], native=True), expected)
            worker.close()

    def test_document_event_never_reaches_a_legacy_command_or_a_tab(self):
        program = self.root / "legacy.py"
        program.write_text("""
API = {"command": 1}
def command(path, event):
    path.touch()
    return {"status": "applied"}
""")
        generation = self.trust("older.panel", program)
        event = dict(surface="page", selection=None, request="a" * 32, id="save", revision=1, document="text")
        with self.assertRaises((EOFError, channel.ProtocolError)):
            self.worker(generation, program).invoke(self.host, "command", event)
        self.assertFalse((self.root / generation / "checkpoint").exists())
        for fields in (dict(surface="tab", selection="1" * 32), dict(value="text"), dict(document="bad\0")):
            with self.assertRaises((EOFError, channel.ProtocolError)):
                self.worker(self.gen, self.fixture).invoke(self.host, "command", dict(event, **fields))
        self.assertFalse((self.root / self.gen / "checkpoint.panel").exists())

    def test_worker_deadline_leaves_sibling_operational(self):
        slow = self.root / "slow.py"
        slow.write_text("import time\ndef step(path, call):\n    time.sleep(20)\n")
        generation = self.trust("slow.sample", slow)
        worker = self.worker(generation, slow)
        sibling = self.worker(self.gen, self.fixture)
        with patch.object(channel, "SECONDS", 0.1):
            with self.assertRaises((TimeoutError, socket.timeout)):
                worker.step(self.host, [])
        self.assertIsNotNone(worker.process.poll())
        self.assertEqual(sibling.step(self.host, [])["status"], "running")

    def test_separate_checkpoints_and_uninterrupted_peer(self):
        sibling = self.trust("two.sample", self.fixture)
        first = self.worker(self.gen, self.fixture)
        other = self.worker(sibling, self.fixture)
        left, right = [], []
        first.step(self.host, left)
        other.step(self.host, right)
        self.assertEqual(left[0]["id"], right[0]["id"])
        self.assertNotEqual(left[0]["target"], right[0]["target"])
        self.host.revoke(self.gen)
        with self.assertRaises(channel.ProtocolError):
            first.step(self.host, [])
        self.assertEqual(other.step(self.host, [])["status"], "running")
        replacement = self.trust("one.sample", self.fixture)
        fresh = self.worker(replacement, self.fixture)
        replay = []
        fresh.step(self.host, replay)
        self.assertEqual(replay[0]["op"], "start")
        self.assertNotEqual(replay[0]["target"], left[0]["target"])

    def test_worker_stops_at_uncertain_send_after_restart(self):
        for phase in ("reserved", "executed"):
            gen = self.trust(phase + ".sample", self.fixture)
            worker = self.worker(gen, self.fixture)
            worker.step(self.host, [])
            self.host.crash = phase
            with self.assertRaises(lab.Interrupted):
                worker.step(self.host, [])
            self.assertIsNotNone(worker.process.poll())
            restarted = self.worker(gen, self.fixture)
            effects = []
            self.assertEqual(restarted.step(self.host, effects)["reason"], "unknown")
            self.assertEqual(effects, [])

    def test_dead_child_does_not_repeat_a_start(self):
        first = self.worker(self.gen, self.fixture)
        first.step(self.host, [])
        first.process.kill()
        first.process.wait(timeout=5)
        with self.assertRaises((OSError, EOFError)):
            first.step(self.host, [])
        restarted = self.worker(self.gen, self.fixture)
        next_step = []
        restarted.step(self.host, next_step)
        self.assertEqual([x["op"] for x in next_step], ["send"])

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_isolated_children(self):
        marker = self.root / "marker"
        marker.write_text("synthetic")
        probe = self.root / "probe.py"
        probe.write_text(
            "from pathlib import Path\n"
            "import os\n"
            "def step(path, call):\n"
            "    path.write_text('saved')\n"
            f"    assert not Path({str(marker)!r}).exists()\n"
            "    assert not Path('/proc').exists() and 'ZERUS_LAB_BWRAP' not in os.environ\n"
            "    assert sorted(p.name for p in Path('/kit').iterdir()) == ['channel.py','fixture.py']\n"
            "    return {'saved': path.read_text()}\n"
        )
        gen = self.trust("probe.sample", probe)
        self.assertEqual(self.worker(gen, probe, True).step(self.host, []), {"saved": "saved"})
        self.assertEqual((self.root / gen / "checkpoint").read_text(), "saved")
        with tempfile.TemporaryDirectory() as root:
            summary, _ = trial.trial(Path(root), isolate=True)
            self.assertEqual(summary["effects"], 100)
