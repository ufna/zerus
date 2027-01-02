"""Use the real guest channel with a scripted port and no agent processes."""

from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
with patch.object(sys, "path", [str(HERE.parents[1]), *sys.path]):
    from scripts.extensions.provider_lab import channel, session_desktop, session_host, views


class DocumentExamples(unittest.TestCase):
    def install(self, name):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.program = HERE / (name + ".py")
        source = self.program.read_text()
        self.assertEqual(session_desktop._manifest(source)[0], "example." + name.replace("_", "-"))
        self.assertEqual(json.loads(source.splitlines()[0].split(": ", 1)[1])["documentBytes"], "65536")
        self.effects = {}
        self.receipts = {}
        self.lose_send = False

    def active(self, generation):
        return {"digest": sha256(self.program.read_bytes()).hexdigest()}

    def connect(self, generation):
        return self.port

    def port(self, request):
        self.assertTrue(session_host._session_request(request))
        op = request["op"]
        if op == "targets":
            return {"targets": ["a" * 32]}
        if op == "receipt":
            body = request["request"]
            if body["op"] in self.effects:
                self.assertEqual(self.effects[body["op"]], body)
            return self.receipts.get(body["op"], {"status": "absent"})
        self.assertIn(op, ("start", "send"))
        self.assertNotIn(op, self.effects)
        self.effects[op] = request
        self.receipts[op] = {"status": "confirmed"}
        if op == "start":
            self.receipts[op]["session"] = "b" * 32
        else:
            self.assertEqual(request["session"], "b" * 32)
            self.assertLessEqual(len(request["text"].encode()), 256)
            if self.lose_send:
                raise ConnectionError("Lost return")
        return {"status": "unknown"}

    def run_guest(self, method=None, **fields):
        # A new worker for every callback exercises checkpoint recovery.
        isolate = os.environ.get("ZERUS_LAB_BWRAP") == "1"
        with closing(channel.Worker(self, self.root, "1" * 32, self.program, isolate, session=True)) as worker:
            if not method:
                return worker.step(self, [], native=True)
            event = dict(surface="page", selection=None) | fields
            result = worker.invoke(self, method, event)
            if method == "view":
                views.validate(result, surface=event["surface"])
            return result

    def test_stock_check_sends_exactly_one_full_document_and_waits_for_the_numeric_receipt(self):
        self.install("stock_check")
        self.assertEqual(self.run_guest()["status"], "draft")
        self.assertEqual(self.run_guest("view", surface="tab", selection="2" * 32)["actions"], [])
        action, = self.run_guest("view")["actions"]
        self.assertEqual(action["document"], {"maxBytes": 65536})
        command = dict(id=action["id"], revision=1, request="c" * 32)
        bad = dict(command, request="d" * 32, document="not a table")
        self.assertEqual(self.run_guest("command", **bad)["status"], "refused")
        text = "A01\t1\t2\nB02\t3\t3\n" * 4096
        self.assertEqual(len(text.encode()), 65536)
        self.assertEqual(self.run_guest("command", **command, document=text)["status"], "applied")
        self.assertEqual(self.run_guest("command", **bad)["status"], "stale")
        self.assertEqual(self.run_guest("outcome", request=command["request"])["status"], "applied")
        self.assertEqual(self.run_guest("view")["actions"], [])
        self.run_guest()
        self.run_guest()
        self.lose_send = True
        with self.assertRaises(ConnectionError):
            self.run_guest()
        self.assertEqual(self.effects["send"]["document"], text)
        self.assertNotIn("resultDocumentBytes", self.effects["send"])
        self.assertEqual(self.run_guest()["status"], "Checking")
        self.receipts["send"]["result"] = 4096
        self.assertEqual(self.run_guest()["status"], "Counts agree")
        self.assertNotIn("A01", json.dumps(self.run_guest("view")))
        self.assertTrue(self.run_guest()["idle"])

    def test_workshop_checks_multibyte_reply_and_shows_only_the_agenda(self):
        self.install("workshop_agenda")
        self.run_guest()
        self.run_guest()
        self.assertEqual(self.effects["send"]["resultDocumentBytes"], 65536)
        self.assertNotIn("resultTextBytes", self.effects["send"])
        self.assertNotIn("document", self.effects["send"])
        self.assertEqual(self.run_guest()["status"], "waiting")
        activity = "水彩" * 116
        text = ("10\t" + activity + "\r\n") * 6
        self.assertGreater(len(text.encode()), channel.MAX_BYTES)
        self.receipts["send"].update(result=60, resultDocument=text,
                                     resultDocumentSha256=sha256(text.encode()).hexdigest())
        self.assertEqual(self.run_guest()["status"], "done")
        self.assertEqual(self.run_guest("view")["rows"], [dict(label="10 min", value=activity)] * 6)

    def test_workshop_never_reissues_on_missing_or_unverifiable_results(self):
        text = "15\tWarm up\n" * 4
        short = "10\tWarm up\n" * 4
        for reply in [dict(status="absent"), dict(status="confirmed", result=60),
                      dict(status="confirmed", result=60, resultDocument=text, resultDocumentSha256="0" * 64),
                      dict(status="confirmed", result=60, resultDocument=short,
                           resultDocumentSha256=sha256(short.encode()).hexdigest())]:
            with self.subTest(reply=reply):
                self.install("workshop_agenda")
                self.run_guest()
                self.run_guest()
                self.receipts["send"] = reply
                self.assertEqual(self.run_guest()["status"], "blocked")
                self.assertTrue(self.run_guest()["idle"])
                self.assertNotIn("Warm up", json.dumps(self.run_guest("view")))


if __name__ == "__main__":
    unittest.main()
