"""Exercise the proposed contract, including failures hidden by the happy path."""

from contextlib import closing
from dataclasses import replace
import json
from pathlib import Path
import tempfile
import unittest

if __package__:
    from . import lab, trial
else:
    import lab
    import trial


class AdmissionTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.host = lab.Lab(self.root / "host")
        self.addCleanup(lambda: self.host.close())
        self.review = lab.Review("one.sample", "a" * 64, "orchard",
                                 (("west", "a"), ("east", "b")),
                                 tuple(lab.VERSIONS), 2, 20, 7200)
        self.gen = self.host.trust(self.review)
        self.call = self.host.connect(self.gen)
        self.a, self.b = self.call({"op": "targets"})["targets"]

    def restart(self):
        self.host.close()
        self.host = lab.Lab(self.root / "host")
        self.call = self.host.connect(self.gen)

    def start(self):
        return self.call(dict(op="start", id="start", target=self.a))["session"]

    def test_scoped_decision_and_versions(self):
        for name, version in (("role", (1, 0)), ("send", (2, 0)), ("send", (1, 1))):
            with self.assertRaises(ValueError):
                lab.negotiate({name: version})
        other = self.host.trust(replace(self.review, project="other"))
        foreign = self.host.connect(other)
        self.assertEqual(foreign(dict(op="start", target=self.a, id="a")), lab.refused("target"))
        session = self.start()
        self.assertEqual(foreign(dict(op="send", session=session, id="s", text="test")),
                         lab.refused("session"))
        self.assertEqual(foreign(dict(op="receipt", id="start")), {"status": "absent"})
        for obj in (dict(op="start", id="bad", target=self.a, account="other"),
                    dict(op="send", id="s", text="a", session=session, generation=other),
                    dict(op="send", id="s", text="é" * 129, session=session),
                    dict(op="events", after=True), dict(op="events", after=-1),
                    dict(op="result", id="s", code=1), dict(op="trust")):
            self.assertEqual(self.call(obj), lab.refused("input"))
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 1)

    def test_receipt_is_not_an_effect_acknowledgement(self):
        gen = self.host.trust(replace(self.review, package="other.sample",
                                      operations=("targets", "start", "send")))
        call = self.host.connect(gen)
        target = call(dict(op="targets"))["targets"][0]
        session = call(dict(op="start", id="x", target=target))["session"]
        send = dict(op="send", id="s", text="example", session=session)
        self.assertEqual(call(send), {"status": "confirmed"})
        self.assertTrue(self.host.result(gen, session, "s", 77))
        self.assertEqual(call(send), {"status": "confirmed"})
        self.assertEqual(call(dict(op="receipt", id="s")), lab.refused("scope"))
        self.assertEqual(call(dict(op="events", after=0)), lab.refused("scope"))
        self.assertEqual(call(dict(send, text="changed")), lab.refused("conflict"))

    def test_trust_survives_restart_and_elapsed_time_until_disabled(self):
        gen = self.host.trust(replace(self.review, package="other.sample", expires=None))
        target = self.host.connect(gen)(dict(op="targets"))["targets"][0]
        self.host.advance(90 * 86400)
        self.restart()
        call = self.host.connect(gen)
        request = dict(op="start", id="s", target=target)
        self.assertEqual(call(request)["status"], "confirmed")
        self.assertEqual(self.host.revoke(gen), "revoked")
        self.assertEqual(call(dict(request, id="t")), lab.refused("disabled"))

    def test_all_owners_share_one_hourly_budget(self):
        gen = self.host.trust(replace(self.review, package="other.sample", per_hour=1))
        call = self.host.connect(gen)
        a, b = call(dict(op="targets"))["targets"]
        first = dict(op="start", id="a", target=a)
        second = dict(op="start", id="b", target=b)
        with closing(lab.Lab(self.root / "host")) as other:
            remote = other.connect(gen)
            response = call(first)
            self.assertEqual(remote(first), response)
            self.assertEqual(remote(second), lab.refused("hourly"))
            self.host.advance(3599)
            self.assertEqual(remote(second), lab.refused("hourly"))
            self.host.advance(1)
            self.assertEqual(remote(second)["status"], "confirmed")
            self.assertEqual(call(dict(first, id="c")), lab.refused("parallel"))
            self.host.advance(3600)
            self.assertEqual(remote(first), lab.refused("disabled"))

    def test_revocation_persists_while_partitioned_and_fences_old_installations(self):
        session = self.start()
        self.host.partition("east")
        self.assertEqual(self.call(dict(op="start", id="east", target=self.b)),
                         lab.refused("target"))
        self.assertEqual(self.host.revoke(self.gen), "pending")
        self.restart()
        self.assertEqual(self.host.revoke(self.gen), "pending")
        request = dict(op="send", id="s", text="example", session=session)
        self.assertEqual(self.call(request), lab.refused("disabled"))
        with self.assertRaises(ValueError):
            self.host.trust(replace(self.review, digest="b" * 64))
        self.host.partition("east", offline=False)
        self.assertEqual(self.host.revoke(self.gen), "revoked")
        self.restart()
        self.assertEqual(self.call(request), lab.refused("disabled"))
        fresh = self.host.connect(self.host.trust(self.review))
        self.assertEqual(fresh(request), lab.refused("session"))
        self.assertEqual(fresh(dict(op="receipt", id="start")), {"status": "absent"})

    def test_old_attempt_cannot_advance_replacement(self):
        session = self.start()
        send = dict(op="send", id="first", session=session, text="message")
        self.call(send)
        self.assertEqual(self.call(dict(send, id="next")), lab.refused("busy"))
        interrupt = dict(op="interrupt", id="stop", session=session, expected="first")
        self.assertEqual(self.call(interrupt)["status"], "confirmed")
        self.assertTrue(self.call(dict(op="receipt", id="first"))["cancelled"])
        self.assertFalse(self.host.result(self.gen, session, "first", 1))
        self.call(dict(send, id="next"))
        self.assertEqual(self.call(dict(interrupt, id="late")), lab.refused("stale"))
        self.assertFalse(self.host.result(self.gen, self.a, "next", 1))
        self.assertTrue(self.host.result(self.gen, session, "next", 1))
        self.assertTrue(self.host.result(self.gen, session, "next", 1))
        self.assertFalse(self.host.result(self.gen, session, "next", 2))
        self.assertTrue(self.host.exit(self.gen, session))
        self.assertEqual(self.call(dict(send, id="other")), lab.refused("session"))

    def test_gap_requires_snapshot_and_separate_result_recovery(self):
        session = self.start()
        for i in range(10):
            rid = f"send-{i}"
            self.call(dict(op="send", id=rid, text="message", session=session))
            self.assertTrue(self.host.result(self.gen, session, rid, 1))
        self.restart()
        self.assertEqual(self.call(dict(op="events", after=0)), {"gap": True})
        snapshot = self.call(dict(op="snapshot"))
        self.assertEqual(snapshot["sessions"], [dict(handle=session, active=None)])
        self.assertEqual(self.call(dict(op="receipt", id="send-0"))["result"], 1)
        cursor = snapshot["cursor"]
        for i in range(4):
            rid = f"more-{i}"
            self.call(dict(op="send", id=rid, text="message", session=session))
            self.assertTrue(self.host.result(self.gen, session, rid, 1))
        first = self.call(dict(op="events", after=cursor))
        self.assertEqual(len(first["events"]), lab.PAGE)
        self.host.exit(self.gen, session)
        second = self.call(dict(op="events", after=first["cursor"]))
        joined = first["events"] + second["events"]
        self.assertEqual([e["seq"] for e in joined], list(range(cursor + 1, cursor + 10)))
        self.assertEqual(joined[-1]["kind"], "exit")

    def test_start_is_not_usable_after_an_uncertain_reservation(self):
        self.host.crash = "reserved"
        req = dict(op="start", target=self.a, id="new")
        with self.assertRaises(lab.Interrupted):
            self.call(req)
        self.restart()
        self.assertEqual(self.call(req), {"status": "unknown"})
        self.assertEqual(self.call(dict(op="snapshot"))["sessions"], [])

    def test_crash_boundaries_do_not_repeat_effects(self):
        for phase in ("reserved", "executed", "confirmed"):
            gen = self.host.trust(replace(self.review, project=phase))
            call = self.host.connect(gen)
            target = call(dict(op="targets"))["targets"][0]
            session = call(dict(op="start", id="s", target=target))["session"]
            message = dict(op="send", id="m", text="message", session=session)
            self.host.crash = phase
            with self.assertRaises(lab.Interrupted):
                call(message)
            self.restart()
            call = self.host.connect(gen)
            status = "confirmed" if phase == "confirmed" else "unknown"
            self.assertEqual(call(dict(op="receipt", id="m")), {"status": status})
            self.assertEqual(call(message), {"status": status})
            self.assertEqual(call(dict(message, id="different")),
                             lab.refused("busy" if phase == "confirmed" else "unsettled"))
            events = call(dict(op="events", after=0))["events"]
            self.assertEqual(sum(e["kind"] == "send" for e in events), int(phase != "reserved"))

    def test_providers_finish_without_new_decisions(self):
        (self.root / "independent").mkdir()
        summary, trace = trial.trial(self.root / "independent")
        self.assertTrue(summary["synthetic"])
        self.assertEqual(summary["trustDecisions"], 2)
        self.assertEqual(summary["effects"], 100)
        self.assertEqual(sum(row.get("id") == "start-1" for row in trace), 2)
        self.assertNotIn("text", json.dumps(trace))


if __name__ == "__main__":
    unittest.main()
