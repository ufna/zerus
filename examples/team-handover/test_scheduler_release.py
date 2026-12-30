"""The scheduler's own checkpoint cannot supply missing owner evidence."""
from copy import deepcopy
import json
from pathlib import Path
import tempfile
import time
import unittest

import scheduler_release as release
from test_queue_proof import Fixture, uid


class Controller(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        first, digest = release.build(root / "a.py", "first")
        self.approved = {"first": digest, "last": release.build(root / "b.py", "last")[1]}
        review = dict(package="trial.switch", project=uid(), sha256=digest, limit=10,
                      expires=int(time.time()) + 600,
                      targets=[dict(machine=uid(), slots=[dict(agent="codex", folder="/tmp")])
                               for _ in range(2)])
        self.host = Fixture.install(root / "issuer", first, review, cli=root / "unused")
        self.addCleanup(self.host.close)
        self.host.origins = {}
        self.host.state_dir.mkdir()
        self.path = self.host.state_dir / "checkpoint"
        self.port = self.host.connect(self.host.generation)
        self.state = dict(schema=1, targets=list(self.host.targets), history=[])
        for i, target in enumerate(self.host.targets, 1):
            request = dict(op="start", id=f"start-{i}", target=target)
            self.assertEqual(self.port(request), {"status": "unknown"})
            self.host.pump()
            self.host.pump()
            reply = self.port(dict(op="receipt", request=request))
            self.state["history"].append(dict(policy="first", request=request, reply=reply))

    def check(self, state, *, draining=False):
        data = json.dumps(state, sort_keys=True, separators=(",", ":")).encode()
        self.path.write_bytes(data)
        self.assertEqual(release.verify(self.host, self.approved, draining=draining), data)

    def send(self):
        handle = self.state["history"][0]["reply"]["session"]
        return dict(op="send", id="job-1", session=handle, text="Add 0 and 19")

    def test_plausible_invented_answer_has_no_authority(self):
        self.check(self.state)
        entry = dict(policy="first", request=self.send(), reply=dict(status="confirmed", result=19))
        self.state["history"].append(entry)
        with self.assertRaises(ValueError):
            self.check(self.state)
        self.assertEqual(len(self.host.audit()), 2)

    def test_only_the_last_unread_result_can_cross(self):
        request = self.send()
        self.port(request)
        self.host.pump()
        entry = dict(policy="first", request=request, reply=None)
        self.state["history"].append(entry)
        self.check(self.state, draining=True)
        with self.assertRaises(ValueError):
            self.check(self.state)
        self.host.answer = 19
        self.host.pump()
        self.check(self.state)
        entry["reply"] = self.port(dict(op="receipt", request=request))
        self.check(self.state)
        for key, value in (("policy", "last"), ("request", dict(request, text="Add 1 and 18")),
                           ("reply", dict(status="confirmed", result=20))):
            state = deepcopy(self.state)
            state["history"][-1][key] = value
            with self.subTest(field=key), self.assertRaises(ValueError):
                self.check(state)
        self.state["history"][0]["reply"] = None
        with self.assertRaises(ValueError):
            self.check(self.state, draining=True)
        self.assertEqual(len(self.host.audit()), 3)

    def test_duplicate_missing_or_reordered_evidence_stops_the_switch(self):
        a, b = self.state["history"]
        for history in ([a], [b, a], [a, a]):
            with self.assertRaises(ValueError):
                self.check(dict(self.state, history=history))

    def test_reader_refuses_links_and_excess_bytes(self):
        self.check(self.state)
        self.path.rename(self.path.with_suffix(".saved"))
        self.path.symlink_to(self.path.with_suffix(".saved"))
        with self.assertRaises(OSError):
            release.verify(self.host, self.approved)
        self.path.unlink()
        self.path.write_bytes(b" " * 4097)
        with self.assertRaises(ValueError):
            release.verify(self.host, self.approved)
