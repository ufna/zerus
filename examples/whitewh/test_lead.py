"""A scripted session/1 port. No native launches, agent calls or planning files."""

import json
from pathlib import Path
import tempfile
import unittest

import lead


TARGET, SESSION = "a" * 32, "b" * 32


class Interrupted(Exception):
    pass


def notice(number, key=1):
    return dict(request=f"{key:032x}", value=json.dumps(dict(round=number, sha256=f"{number:064x}")))


class Lead(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "checkpoint"
        self.effects, self.replies, self.calls = {}, {}, []
        self.interrupt = self.refuse = None

    def port(self, message):
        self.calls.append(message)
        if message["op"] == "targets":
            self.assertEqual(message, {"op": "targets"})
            return {"targets": [TARGET]}
        if message["op"] == "receipt":
            original = message["request"]
            key = original["id"]
            if key not in self.effects:
                return {"status": "absent"}
            self.assertEqual(original, self.effects[key])
            return self.replies[key].copy()
        key = message["id"]
        self.assertNotIn(key, self.effects, "An original effect was replayed")
        self.effects[key] = message.copy()
        if message["op"] == "start":
            self.assertEqual(message, dict(op="start", id="lead", target=TARGET))
            self.replies[key] = dict(status="confirmed", session=SESSION)
        else:
            self.assertEqual(set(message), {"op", "session", "id", "text"})
            self.assertEqual((message["op"], message["session"]), ("send", SESSION))
            self.replies[key] = dict(status="confirmed")
        if self.interrupt == key:
            raise Interrupted
        if self.refuse == key:
            return dict(status="refused", reason="stale")
        return {"status": "unknown"}

    def step(self, status, number=1, result=None):
        self.calls.clear()
        answer = lead.native_step(self.path, self.port)
        expected = dict(status=status, round=number, sha256=f"{number:064x}" if number else "")
        if result is not None:
            expected["result"] = result
        self.assertEqual(answer, expected)
        self.assertLessEqual(len(self.calls), 4)
        self.assertLessEqual(sum(c["op"] in ("start", "send") for c in self.calls), 1)

    def notify(self, event, status="applied"):
        self.assertEqual(lead.notify(self.path, event), {"status": status})

    def first_send(self):
        self.notify(notice(1))
        self.step("working")
        self.step("working")
        self.step("working")
        self.step("waiting")

    def test_idle_until_notified_then_eight_distinct_proposals_on_one_session(self):
        self.step("idle", 0)
        self.assertFalse(self.calls)
        answers = (1, 2, 0, 2**32-1, 1, 1, 2, 1)
        for n, result in enumerate(answers, 1):
            event = notice(n, n)
            self.notify(event)
            self.notify(event)
            if n == 1:
                self.step("working")
                self.step("working")
            self.step("working", n)
            key = f"proposal-{n}"
            text = self.effects[key]["text"]
            for value in (f"brief-{n}.txt", f"proposal-{n}.json", f"{n:064x}", "sha256sum", "whitewh.team/1",
                          "0o600", "O_EXCL", "Report 1", "Report 2"):
                self.assertIn(value, text)
            self.assertLessEqual(len(text.encode()), 1024)
            self.step("waiting", n)
            self.replies[key]["result"] = result
            status = "ready" if result == 1 else "refused"
            self.step(status, n, result)
            self.step(status, n, result)
            self.assertFalse(self.calls)
        self.notify(notice(9, 9), "refused")
        self.notify(notice(1))
        self.step("ready", 8, 1)
        self.assertEqual(list(self.effects), ["lead"] + [f"proposal-{n}" for n in range(1, 9)])

    def test_notification_replay_conflict_and_rejected_round_never_becomes_approved(self):
        first, too_soon = notice(1), notice(2, 2)
        lookup = dict(request=first["request"])
        self.assertEqual(lead.outcome(self.path, lookup), {"status": "unknown"})
        self.step("idle", 0)
        self.assertEqual(lead.outcome(self.path, lookup), {"status": "absent"})
        self.first_send()
        self.assertEqual(lead.outcome(self.path, lookup), {"status": "applied"})
        self.notify(notice(2), "refused")
        self.notify(too_soon, "refused")
        self.replies["proposal-1"]["result"] = 1
        self.step("ready", 1, 1)
        self.notify(too_soon, "refused")
        self.assertEqual(lead.outcome(self.path, dict(request=too_soon["request"])), {"status": "refused"})
        self.notify(notice(1, 3), "refused")
        self.notify(notice(3, 4), "refused")
        self.notify(notice(2, 5))
        self.step("working", 2)

    def test_invalid_assignments_cannot_start_a_session(self):
        raw = notice(1)["value"]
        bad = (None, {}, "", "x" * 1025, "[]", raw[:-1], raw + "\n", raw.replace("1,", "true,"),
               raw.replace("1,", "1.0,"), raw.replace("1,", "0,"), raw.replace("0", "A"),
               raw.replace("00", "0"), raw.replace("{", '{"round":1,'), raw.replace("{", '{"path":"out",'))
        for n, value in enumerate(bad):
            self.notify(dict(notice(1, n), value=value), "refused")
        self.notify(dict(notice(1), request="bad"), "refused")
        self.step("idle", 0)
        self.assertFalse(self.calls)

    def test_interrupted_launch_and_send_only_read_the_original_receipt(self):
        self.notify(notice(1))
        for key, status in (("lead", "working"), ("proposal-1", "waiting")):
            self.interrupt = key
            with self.assertRaises(Interrupted):
                lead.native_step(self.path, self.port)
            self.step(status)
            self.assertEqual(self.calls, [dict(op="receipt", request=self.effects[key])])
        self.replies["proposal-1"]["result"] = 1
        self.step("ready", 1, 1)

    def test_ambiguous_or_malformed_receipt_never_permits_a_later_round(self):
        self.first_send()
        for i, reply in enumerate([{"status": "unknown"}, {"status": "absent"}]
                                  + [dict(status="confirmed", result=value) for value in
                                     (True, "1", None, 1.0, -1, 2**32)]):
            self.replies["proposal-1"] = reply
            self.step("unknown")
            self.assertEqual(self.calls, [dict(op="receipt", request=self.effects["proposal-1"])])
            self.notify(notice(2, i + 2), "refused")
        self.replies["proposal-1"] = dict(status="confirmed", result=2)
        self.step("refused", 1, 2)
        self.notify(notice(2, 10))

    def test_direct_refusal_has_no_result_and_stops_the_planner(self):
        self.refuse = "proposal-1"
        self.notify(notice(1))
        self.step("working")
        self.step("working")
        self.step("refused")
        self.notify(notice(2, 2), "refused")
        self.step("refused")
        self.assertFalse(self.calls)

    def test_refused_start_never_uses_another_target(self):
        self.refuse = "lead"
        self.notify(notice(1))
        self.step("refused")
        self.notify(notice(2, 2), "refused")
        self.step("refused")
        self.assertFalse(self.calls)
        self.assertEqual(list(self.effects), ["lead"])

    def test_missing_ledger_does_not_authorize_another_start(self):
        self.first_send()
        self.path.unlink()
        self.assertEqual(lead.outcome(self.path, dict(request=notice(1)["request"])), {"status": "unknown"})
        with self.assertRaises(ValueError):
            lead.native_step(self.path, self.port)
