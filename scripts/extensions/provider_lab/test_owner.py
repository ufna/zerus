"""Owner crash and revocation boundaries, with no live agent or network."""

from contextlib import closing
import json
import os
from pathlib import Path
import tempfile
import unittest

if __package__:
    from . import channel, lab, owner
else:
    import channel
    import lab
    import owner


@unittest.skipUnless(os.name == "posix", "requires POSIX sockets and SIGKILL")
class MatrixTests(unittest.TestCase):
    def test_disconnects_and_partition(self):
        evidence = json.loads(json.dumps(owner.run_fault_matrix()))
        self.assertEqual(len(evidence["cases"]), 16)
        for role in ("provider", "supervisor", "agent", "transport"):
            cases = [row for row in evidence["cases"] if row["killed"] == role]
            self.assertEqual([(r["phase"], r["receipt"], r["effects"]) for r in cases], [
                ("before", "absent", 0), ("reserved", "unknown", 0),
                ("executed", "unknown", 1), ("confirmed", "confirmed", 1),
            ])
            self.assertEqual([r["duplicateAndConflictChecked"] for r in cases],
                             [False, True, True, True])
        self.assertEqual(evidence["partition"], {
            "pending": ["east"], "admittedWhilePending": 1, "afterAcknowledgement": 0,
        })


@unittest.skipUnless(os.name == "posix", "requires POSIX sockets and SIGKILL")
class BindingTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "west"
        self.request = owner._request()
        self.old = self.request["session"]
        self.new = "b" * 32
        owner._create(self.root, "west", self.old)

    def call(self, request=None, **options):
        return owner._call(self.root, "west", 1, self.request if request is None else request,
                           **options)

    def effects(self):
        return (self.root / "effects").read_text().splitlines()

    def test_recheck_launch_and_reject_reused_handles(self):
        def replace(phase):
            if phase == "before":
                self.assertTrue(owner._change(self.root, "west", 1, self.old, self.new))

        self.assertEqual(self.call(hook=replace), lab.refused("stale"))
        self.assertFalse(owner._change(self.root, "west", 1, self.new, self.old))
        lookup = {"op": "receipt", "request": self.request}
        self.assertEqual(self.call(lookup), {"status": "absent"})
        self.assertEqual(self.effects(), [])

    def test_recheck_generation_and_isolate_old_fence(self):
        def upgrade(phase):
            if phase == "before":
                self.assertTrue(owner._change(self.root, "west", 1, self.old, self.new, True))

        self.assertEqual(self.call(hook=upgrade), lab.refused("disabled"))
        self.assertFalse(owner._change(self.root, "west", 1, self.new, "c" * 32, True))
        self.assertEqual(owner._revoke({"west": self.root}, 1), ["west"])
        request = dict(self.request, session=self.new)
        self.assertEqual(self.call(request), lab.refused("disabled"))
        self.assertEqual(owner._call(self.root, "west", 2, request), {"status": "confirmed"})
        self.assertEqual(self.effects(), ["request-1"])

    def test_revocation_before_commit(self):
        def revoke(phase):
            if phase == "before":
                self.assertEqual(owner._revoke({"west": self.root}, 1), [])

        self.assertEqual(self.call(hook=revoke), lab.refused("disabled"))
        self.assertFalse(owner._change(self.root, "west", 1, self.old, self.new))
        self.assertEqual(self.call(), lab.refused("disabled"))
        self.assertEqual(self.effects(), [])

    def test_revocation_after_commit_allows_only_the_admitted_operation(self):
        def revoke(phase):
            if phase == "reserved":
                self.assertEqual(owner._revoke({"west": self.root}, 1), [])

        self.assertEqual(self.call(hook=revoke), {"status": "confirmed"})
        self.assertEqual(self.call(dict(self.request, id="later")), lab.refused("disabled"))
        self.assertEqual(self.effects(), ["request-1"])

    def test_unknown_survives_upgrade_without_granting_a_replay(self):
        self.assertEqual(self.call(fault=("supervisor", "executed")), {"status": "disconnected"})
        self.assertEqual(self.call(dict(self.request, id="new")), lab.refused("unsettled"))
        self.assertEqual(self.call(dict(self.request, session=self.new)), lab.refused("conflict"))
        self.assertTrue(owner._change(self.root, "west", 1, self.old, self.new, True))
        self.assertEqual(self.call(), lab.refused("disabled"))
        self.assertEqual(owner._call(self.root, "west", 2, self.request), lab.refused("stale"))
        with closing(owner._connect(self.root)) as db:
            row = db.execute("SELECT generation,id,status FROM receipts").fetchall()
        self.assertEqual(row, [(1, "request-1", "unknown")])
        self.assertEqual(self.effects(), ["request-1"])

    def test_concurrent_duplicate_and_conflict_under_reservation(self):
        def probe(phase):
            if phase == "reserved":
                self.assertEqual(self.call(), {"status": "unknown"})
                conflict = dict(self.request, text="changed")
                self.assertEqual(self.call(conflict), lab.refused("conflict"))
                self.assertEqual(self.effects(), [])

        self.assertEqual(self.call(hook=probe), {"status": "confirmed"})
        duplicate = dict(reversed(list(self.request.items())))
        self.assertEqual(self.call(duplicate), {"status": "confirmed"})
        changed = dict(self.request, text="synthetic ")
        self.assertEqual(self.call({"op": "receipt", "request": changed}), lab.refused("conflict"))
        self.assertEqual(self.effects(), ["request-1"])

    def test_wire_cannot_select_an_owner_generation_or_control_operation(self):
        self.assertEqual(owner._call(self.root, "east", 1, self.request), lab.refused("disabled"))
        for request in [dict(self.request, owner="east"), dict(self.request, generation=1),
                        dict(self.request, text="x" * 257), {"revoke": True},
                        {"op": "start", "id": "request-1", "target": self.old}]:
            self.assertEqual(self.call(request), lab.refused("input"))
        with self.assertRaises(channel.ProtocolError):
            self.call(dict(self.request, text="x" * channel.MAX_BYTES))
        self.assertEqual(self.effects(), [])


if __name__ == "__main__":
    unittest.main()
