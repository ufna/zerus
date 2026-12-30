"""Disposable repositories, actual operator lifecycle, inert work artifacts.

No CLI, agent, compiler, candidate program, remote or production ref is run.
"""
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import provider_build as builder
import repository_authority as authority

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
try:
    from scripts.extensions.provider_lab import session_host, session_update
finally:
    sys.path.pop(0)


def inert_artifact(folder, source, stack):
    if source != builder.SOURCE:
        raise AssertionError("unexpected fixture source")
    artifact = folder / "sum"
    artifact.write_bytes(b"inert synthetic work artifact\n")
    pin = builder._pin(stack, artifact)
    return 9455, pin, builder._sha(artifact.read_bytes())


class RepositoryAuthority(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        operator = root / "operator"
        operator.mkdir(mode=0o700)
        (operator / "operator.db").touch(mode=0o600)
        program = b"# synthetic provider v1\n"
        self.original = builder._sha(program)
        # Seed a zero-budget installation: no native grants, calls or processes.
        with closing(sqlite3.connect(operator / "operator.db")) as db, db:
            db.executescript(session_host.SCHEMA)
            db.execute("INSERT INTO installation VALUES(?,?,?,?,?,'active',?)",
                       (str(uuid.uuid4()), self.original, int(time.time()) + 600, 0, b"[]", program))
            db.execute("INSERT INTO owners(machine,approval,closed) VALUES(?,?,1)",
                       ("synthetic", b'{"package":"example.provider","project":"synthetic"}'))
        self.host = session_host.Host(operator, cli=str(root / "unavailable-cli"))
        self.addCleanup(self.host.close)
        self.enterContext(patch.object(builder, "_compile", side_effect=inert_artifact))
        self.job = self.enterContext(builder.fixture())
        self.receipt = self.job.build("work-1")
        self.v2 = root / "v2.py"
        self.v2.write_bytes(b"# synthetic provider v2\n")

    def proposal(self):
        return authority.proposal(self.host, self.job, "work-1", self.receipt)

    def approve(self):
        return authority.approve(self.host, self.job, "work-1", self.receipt, self.proposal())

    def publish(self, token, **kwargs):
        return authority.publish(self.host, token, kwargs.get("job", self.job),
                                 kwargs.get("request", "work-1"), kwargs.get("receipt", self.receipt))

    def refs(self):
        return builder.git(self.job.checkout, "for-each-ref", "--format=%(refname) %(objectname)")

    def test_exact_explicit_scope_and_one_isolated_ref(self):
        before = self.refs()
        proposal = self.proposal()
        with self.assertRaisesRegex(builder.ReviewError, "missing_repository_authority"):
            self.publish("no-approval")
        for field in ("activation", "program", "repository", "base", "head", "resultRef", "operation"):
            with self.subTest(field=field), self.assertRaisesRegex(builder.ReviewError, "unapproved"):
                authority.approve(self.host, self.job, "work-1", self.receipt,
                                  dict(proposal, **{field: "foreign"}))
        self.assertEqual(self.refs(), before)
        token = self.approve()
        result = self.publish(token)
        self.assertEqual(result, dict(status="confirmed", ref=proposal["resultRef"], head=proposal["head"]))
        self.assertEqual(self.publish(token), result)
        self.assertEqual(self.refs(), before + (result["ref"] + " " + result["head"] + "\n").encode())
        with self.assertRaises(sqlite3.IntegrityError):
            self.approve()

    def test_actual_switch_and_rollback_never_inherit_grant(self):
        token = self.approve()
        old = self.host.generation
        self.assertEqual(session_update.upgrade(self.host, self.v2, builder._sha(self.v2.read_bytes())), "active")
        with self.assertRaisesRegex(builder.ReviewError, "wrong_repository_authority"):
            self.publish(token)
        self.assertEqual(session_update.rollback(self.host, self.original), "active")
        self.assertNotEqual(self.host.generation, old)
        with self.assertRaisesRegex(builder.ReviewError, "wrong_repository_authority"):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())

    def test_actual_disable_and_explicit_revoke(self):
        token = self.approve()
        authority.revoke(self.host, token)
        with self.assertRaisesRegex(builder.ReviewError, "repository_attempt_fenced"):
            self.publish(token)
        self.host.revoke()
        with self.assertRaisesRegex(builder.ReviewError, "inactive_repository_authority"):
            self.publish(token)

    def test_pending_switch_and_expiry_fence(self):
        token = self.approve()
        with patch.object(session_update, "_draining", return_value=True):
            self.assertEqual(session_update.upgrade(self.host, self.v2, builder._sha(self.v2.read_bytes())), "pending")
        with self.assertRaisesRegex(builder.ReviewError, "repository_switch_pending"):
            self.publish(token)
        session_update.cancel(self.host)
        self.host._until = time.monotonic() - 1
        with self.assertRaisesRegex(builder.ReviewError, "inactive_repository_authority"):
            self.publish(token)

    def test_original_work_request_and_artifact_required(self):
        token = self.approve()
        for changes in (dict(request="work-2"), dict(receipt=dict(self.receipt, value=1))):
            with self.assertRaises(builder.ReviewError):
                self.publish(token, **changes)
        with builder.fixture() as other:
            other_receipt = other.build("work-1")
            with self.assertRaisesRegex(builder.ReviewError, "wrong_repository_authority"):
                self.publish(token, job=other, receipt=other_receipt)
        raw = self.job.artifact.read_bytes()
        self.job.artifact.unlink()
        self.job.artifact.write_bytes(raw)
        with self.assertRaises(builder.ReviewError):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())

    def test_changed_review_and_base_fail_closed(self):
        token = self.approve()
        builder.git(self.job.checkout, "update-ref", builder.BASE, self.receipt["head"])
        with self.assertRaises(builder.ReviewError):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())

    def test_lost_response_and_existing_ref_never_replay(self):
        token = self.approve()
        original = authority.git
        writes = []
        def lose(repo, *args, **kwargs):
            result = original(repo, *args, **kwargs)
            if args[0] == "update-ref":
                writes.append(args)
                raise TimeoutError("synthetic lost Git acknowledgement")
            return result
        with patch.object(authority, "git", side_effect=lose), self.assertRaises(TimeoutError):
            self.publish(token)
        self.assertEqual(len(writes), 1)
        self.assertIn(b"refs/provider-results", self.refs())
        with self.assertRaisesRegex(builder.ReviewError, "repository_attempt_fenced"):
            self.publish(token)
        # A new adapter/connection cannot erase the durable unknown reservation.
        restarted = session_host.Host(self.host.root, cli=self.host.cli)
        try:
            with self.assertRaisesRegex(builder.ReviewError, "repository_attempt_fenced"):
                authority.publish(restarted, token, self.job, "work-1", self.receipt)
        finally:
            restarted.close()

    def test_competing_ref_is_preserved(self):
        proposal = self.proposal()
        token = self.approve()
        builder.git(self.job.checkout, "update-ref", proposal["resultRef"], proposal["base"])
        before = self.refs()
        with self.assertRaises(builder.ReviewError):
            self.publish(token)
        self.assertEqual(self.refs(), before)
        with self.assertRaisesRegex(builder.ReviewError, "repository_attempt_fenced"):
            self.publish(token)

    def test_changed_base_between_check_and_write_is_conditionally_refused(self):
        token = self.approve()
        original = authority.git
        def move_base(repo, *args, **kwargs):
            if args[0] == "update-ref":
                original(repo, "update-ref", builder.BASE, self.receipt["head"])
            return original(repo, *args, **kwargs)
        with patch.object(authority, "git", side_effect=move_base), self.assertRaises(builder.ReviewError):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())
        row = self.host.db.execute("SELECT status FROM repository_approvals WHERE token=?", (token,)).fetchone()
        self.assertEqual(row[0], "unknown")

    def test_interrupted_before_git_stays_unknown_even_if_ref_absent(self):
        token = self.approve()
        original = authority._proposal
        def close_after_reservation(*args):
            row = self.host.db.execute("SELECT status FROM repository_approvals WHERE token=?", (token,)).fetchone()
            if row[0] == "unknown":
                raise TimeoutError("synthetic interruption before write")
            return original(*args)
        with patch.object(authority, "_proposal", side_effect=close_after_reservation), self.assertRaises(TimeoutError):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())
        with self.assertRaisesRegex(builder.ReviewError, "repository_attempt_fenced"):
            self.publish(token)

    def test_confirmed_result_cannot_mask_changed_ref(self):
        token = self.approve()
        result = self.publish(token)
        base = self.proposal()["base"]
        builder.git(self.job.checkout, "update-ref", result["ref"], base)
        with self.assertRaisesRegex(builder.ReviewError, "changed_published_result"):
            self.publish(token)

    def test_expiry_during_original_work_verification_refuses(self):
        token = self.approve()
        original = self.job.verify
        calls = []
        def expire(*args):
            value = original(*args)
            calls.append(None)
            if len(calls) == 2:  # After the durable unknown reservation.
                self.host._until = time.monotonic() - 1
            return value
        with patch.object(self.job, "verify", side_effect=expire), self.assertRaisesRegex(
                builder.ReviewError, "inactive_repository_authority"):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())
        self.assertEqual(self.host.db.execute(
            "SELECT status FROM repository_approvals WHERE token=?", (token,)).fetchone()[0], "unknown")

    def test_expiry_after_prepared_ref_checks_never_commits(self):
        token = self.approve()
        original = authority._direct_refs
        def expire(*args):
            original(*args)
            self.host._until = time.monotonic() - 1
        with patch.object(authority, "_direct_refs", side_effect=expire), self.assertRaisesRegex(
                builder.ReviewError, "inactive_repository_authority"):
            self.publish(token)
        self.assertNotIn(b"refs/provider-results", self.refs())

    def test_symbolic_same_oid_refs_and_dangling_result_cannot_commit(self):
        for change in ("head", "base", "candidate", "dangling-result", "symlink-result"):
            with self.subTest(change=change), builder.fixture() as job:
                receipt = job.build("scoped-work")
                proposal = authority.proposal(self.host, job, "scoped-work", receipt)
                token = authority.approve(self.host, job, "scoped-work", receipt, proposal)
                original = authority.git
                def replace(repo, *args, **kwargs):
                    if args[0] == "update-ref":
                        # Change only after original work verification, before
                        # Git prepares its locks. All edits remain synthetic.
                        if change == "head":
                            original(repo, "symbolic-ref", "HEAD", "refs/heads/candidate")
                        elif change in ("base", "candidate"):
                            ref = builder.BASE if change == "base" else "refs/heads/candidate"
                            oid = proposal["base"] if change == "base" else proposal["head"]
                            original(repo, "update-ref", "refs/heads/alias", oid)
                            original(repo, "symbolic-ref", ref, "refs/heads/alias")
                        elif change == "dangling-result":
                            original(repo, "symbolic-ref", proposal["resultRef"], "refs/heads/missing")
                        else:
                            common, _ = authority.repository(job.checkout)
                            path = common / proposal["resultRef"]
                            path.parent.mkdir(parents=True, exist_ok=True)
                            path.symlink_to("missing-result")
                    return original(repo, *args, **kwargs)
                with patch.object(authority, "git", side_effect=replace), self.assertRaises(builder.ReviewError):
                    authority.publish(self.host, token, job, "scoped-work", receipt)
                self.assertIsNone(authority._observed(job, proposal["resultRef"]))
                if change == "dangling-result":
                    self.assertEqual(original(job.checkout, "symbolic-ref", proposal["resultRef"]),
                                     b"refs/heads/missing\n")
                elif change == "symlink-result":
                    common, _ = authority.repository(job.checkout)
                    self.assertTrue((common / proposal["resultRef"]).is_symlink())
                self.assertEqual(self.host.db.execute(
                    "SELECT status FROM repository_approvals WHERE token=?", (token,)).fetchone()[0], "unknown")

    def test_prepared_checks_hold_all_git_ref_locks(self):
        token = self.approve()
        original = authority._direct_refs
        seen = []
        def check(job, expected):
            common, _ = authority.repository(job.checkout)
            for path in (job._admin / "HEAD.lock", common / (builder.BASE + ".lock"),
                         common / "refs/heads/candidate.lock", common / (expected["resultRef"] + ".lock")):
                self.assertTrue(path.is_file(), str(path))
            seen.append(True)
            original(job, expected)
        with patch.object(authority, "_direct_refs", side_effect=check):
            self.publish(token)
        self.assertEqual(seen, [True])

    def test_failed_prepared_callback_aborts_and_releases_locks(self):
        ref = "refs/provider-results/callback-probe"
        data = (f"start\ncreate {ref} {self.receipt['head']}\nprepare\n").encode("ascii")
        def refuse():
            raise builder.ReviewError("synthetic_prepared_refusal")
        for callback, reason in ((lambda: False, "git_failed"), (refuse, "synthetic_prepared_refusal")):
            with self.subTest(reason=reason), self.assertRaisesRegex(builder.ReviewError, reason):
                builder.git(self.job.checkout, "update-ref", "--no-deref", "--stdin", data=data,
                            verify_prepared=callback)
            self.assertIsNone(authority._observed(self.job, ref))
            common, _ = authority.repository(self.job.checkout)
            self.assertFalse((common / (ref + ".lock")).exists())

    def test_status_and_revoke_missing_without_creating_ledger(self):
        before = self.host.db.total_changes
        self.assertEqual(authority.status(self.host, "missing"), {"status": "missing"})
        self.assertEqual(authority.revoke(self.host, "missing"), {"status": "missing"})
        self.assertFalse(self.host._has("repository_approvals"))
        self.assertEqual(self.host.db.total_changes, before)
        token = self.approve()
        for missing in ("missing", "../../untrusted/path", "x' OR 1=1 --"):
            self.assertEqual(authority.status(self.host, missing), {"status": "missing"})
            self.assertEqual(authority.revoke(self.host, missing), {"status": "missing"})
        self.assertEqual(authority.status(self.host, token)["status"], "approved")

    def test_status_preserves_evidence_after_work_context_closes(self):
        records = []
        for outcome in ("approved", "revoked", "confirmed", "unknown"):
            with self.subTest(outcome=outcome), builder.fixture() as job:
                receipt = job.build("status-work")
                reviewed = authority.proposal(self.host, job, "status-work", receipt)
                token = authority.approve(self.host, job, "status-work", receipt, reviewed)
                if outcome == "revoked":
                    self.assertEqual(authority.revoke(self.host, token)["status"], "revoked")
                elif outcome in ("confirmed", "unknown"):
                    original = authority.git
                    def lose(repo, *args, **kwargs):
                        result = original(repo, *args, **kwargs)
                        if args[0] == "update-ref" and outcome == "unknown":
                            raise TimeoutError("synthetic lost acknowledgement")
                        return result
                    with patch.object(authority, "git", side_effect=lose):
                        if outcome == "unknown":
                            with self.assertRaises(TimeoutError):
                                authority.publish(self.host, token, job, "status-work", receipt)
                        else:
                            authority.publish(self.host, token, job, "status-work", receipt)
                    self.assertEqual(authority._observed(job, reviewed["resultRef"]), reviewed["head"])
                expected = dict(status=outcome, activation=reviewed["activation"], scope=reviewed)
                self.assertEqual(authority.status(self.host, token), expected)
            self.assertFalse(job.checkout.exists())
            records.append((token, expected))

        self.host.revoke()
        reopened = session_host.Host(self.host.root, cli=self.host.cli)
        try:
            before = reopened.db.total_changes
            with patch.object(authority, "git", side_effect=AssertionError("no Git lookup")):
                for token, expected in records:
                    self.assertEqual(authority.status(reopened, token), expected)
            self.assertEqual(reopened.db.total_changes, before)
            for token, expected in records:
                returned = authority.revoke(reopened, token)
                self.assertEqual(returned, dict(expected, status=("revoked" if expected["status"] == "approved"
                                                                else expected["status"])))
        finally:
            reopened.close()

    def test_disable_busy_timeout_is_not_acknowledged(self):
        token = self.approve()
        competitor = session_host.Host(self.host.root, cli=self.host.cli)
        self.addCleanup(competitor.close)
        competitor.db.execute("PRAGMA busy_timeout=10")
        original = authority._direct_refs
        checked = []
        def attempt_disable(job, expected):
            original(job, expected)
            # The existing Host's first closing write cannot acquire the SQLite
            # writer lease while this prepared publication is admitted.
            with self.assertRaisesRegex(sqlite3.OperationalError, "locked"):
                competitor.revoke()
            self.assertEqual(competitor._status(), "active")
            self.assertEqual(authority.status(competitor, token)["status"], "unknown")
            checked.append(True)
        with patch.object(authority, "_direct_refs", side_effect=attempt_disable):
            self.publish(token)
        self.assertEqual(checked, [True])
        self.assertEqual(authority.status(competitor, token)["status"], "confirmed")
        self.assertEqual(competitor._status(), "active")
        competitor.revoke()  # A separate explicit retry after publication settles.
        self.assertEqual(competitor._status(), "revoked")
        self.assertEqual(authority.status(competitor, token)["status"], "confirmed")

    def test_publication_holds_existing_operator_writer_lease(self):
        token = self.approve()
        original = authority.git
        def observe(repo, *args, **kwargs):
            if args[0] == "update-ref":
                with closing(sqlite3.connect(self.host.root / "operator.db", timeout=0)) as competitor:
                    with self.assertRaisesRegex(sqlite3.OperationalError, "locked"):
                        competitor.execute("UPDATE installation SET state='closing'")
            return original(repo, *args, **kwargs)
        with patch.object(authority, "git", side_effect=observe):
            self.assertEqual(self.publish(token)["status"], "confirmed")


if __name__ == "__main__":
    unittest.main()
