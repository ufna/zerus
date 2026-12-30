"""Trusted side of the review example. Only check.py is loaded by the SDK."""
from contextlib import closing, contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import tempfile
import uuid

import proof
from scripts.extensions.provider_lab.session_host import Host

PROGRAM = Path(__file__).with_name("check.py")
MAX_BYTES = 512 * 1024


def digest(data):
    return hashlib.sha256(data).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def read(path):
    with path.open("rb") as source:
        data = source.read(MAX_BYTES + 1)
    require(len(data) <= MAX_BYTES, "Oversized record")
    return json.loads(data)


def record(path, value):
    """Publish a complete immutable record inside the private operator directory."""
    data = encode(value)
    require(len(data) <= MAX_BYTES, "Oversized record")
    with tempfile.NamedTemporaryFile(dir=path.parent) as staged:
        staged.write(data)
        staged.flush()
        os.fsync(staged.fileno())
        os.link(staged.name, path)
        fd = os.open(path.parent, os.O_DIRECTORY | os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def stage(root, hold, snapshot, case, target, expires):
    """One user-approved installation per transfer. Staging grants nothing."""
    case = proof.validate_case(case)
    require(hold["transfer"] == case["nonce"] and len(target["slots"]) == 1
            and hold["program"] == digest(PROGRAM.read_bytes())
            and hold["task"] == snapshot["uuid"]
            and hold["history_revision"] == snapshot["history_revision"], "Wrong source")
    # Local projects may predate UUIDs. The approval is scoped to this source
    # team and project, independent of the program and the individual transfer.
    project = str(uuid.uuid5(uuid.UUID(snapshot["team_id"]), snapshot["project"]))
    review = dict(package="example.review", project=project, sha256=hold["program"],
                  expires=expires, limit=2, per_hour=2, targets=[target])
    root.mkdir(mode=0o700)
    record(root / "draft", dict(hold=hold, snapshot=snapshot, case=case, review=review))


@contextmanager
def locked(root):
    # The SDK serializes the individual calls. Serialise phase changes too.
    with (root / "draft").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield read(root / "draft")


def cancel(root):
    """Only unused drafts can be cancelled. A lost enrollment is not unused."""
    with locked(root) as draft:
        require(not (root / "activated").exists() and not (root / "operator").exists(),
                "Already activated")
        if not (root / "cancelled").exists():
            record(root / "cancelled", draft["hold"]["transfer"])


def activate(root, cli, hold, snapshot):
    """Compare the disabled draft with new reads at the source before installation."""
    activate_program(root, cli, hold, snapshot, PROGRAM, "example.review")


def activate_program(root, cli, hold, snapshot, program, package, approval=None):
    with locked(root) as draft:
        fingerprint = digest(encode(draft))
        require(not (root / "cancelled").exists() and not (root / "activated").exists()
                and not (root / "operator").exists()
                and (approval is None or approval == fingerprint)
                and draft["review"]["package"] == package
                and draft["review"]["sha256"] == digest(program.read_bytes())
                and encode(draft["hold"]) == encode(hold) and encode(draft["snapshot"]) == encode(snapshot),
                "Draft cancelled or source changed")
        # A surviving preparing marker proves the first owner call was
        # impossible, even if creation of the SQLite file was interrupted.
        record(root / "preparing", fingerprint)
        with closing(Host.prepare(root / "operator", program, draft["review"], cli=cli)) as host:
            (root / "preparing").rename(root / "activated")
            fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)
            host.enroll()
            initialize(root, draft, host)


def initialize(root, draft, host):
    """Complete an interrupted first install only from its existing journal."""
    decision, = host.control(limit=2)
    review = draft["review"]
    require(decision["action"] == "install" and decision["outcome"] == "approved"
            and decision["budget"] == review["limit"] and decision["project"] == review["project"]
            and decision["package"] == review["package"]
            and decision["program_digest"] == review["sha256"]
            and decision["expires"] == review["expires"]
            and list(host.targets.values()) == review["targets"], "Unexpected activation")
    if not host.active(host.generation):
        host.enroll()
    require(not host.audit(limit=1), "Missing active record")
    host.state_dir.mkdir(mode=0o700, exist_ok=True)
    checkpoint = host.state_dir / "checkpoint"
    if not checkpoint.exists():
        record(checkpoint, draft["case"])
    require(read(checkpoint) == draft["case"], "Changed case")
    record(root / "generation", host.generation)


def abandon(root, cli):
    """Stop admissions. Only an unambiguous closure produces a discard request."""
    return abandon_program(root, cli, release)


def abandon_program(root, cli, make_discard):
    with locked(root) as draft:
        transfer = draft["hold"]["transfer"]
        if not (root / "cancelled").exists():
            operator = root / "operator"
            if (root / "preparing").exists():
                require(read(root / "preparing") == digest(encode(draft))
                        and not any((root / p).exists() for p in ("activated", "generation", "proof")),
                        "Ambiguous activation")
            else:
                require(read(root / "activated") == digest(encode(draft)), "Changed activation")
                require(operator.is_dir(), "Lost operator journal")
                with closing(Host(operator, cli=cli)) as host:
                    if (root / "generation").exists():
                        require(host.generation == read(root / "generation"), "Replaced installation")
                    host.revoke()
                    budget = draft["review"]["limit"]
                    require(type(budget) is int and 1 <= budget <= 18, "Invalid budget")
                    rows = host.audit(limit=budget + 1)
                    require(len(rows) <= budget and all(
                        r["state"] == "refused" or
                        (r["state"] == "confirmed" and (r["op"] == "start" or r["result"] is not None))
                        for r in rows), "Unresolved effect. Keep the operator journal for investigation.")
                    host.remove()
            record(root / "cancelled", transfer)
        require(read(root / "cancelled") == transfer, "Unrelated discard")
        return make_discard(draft["hold"], draft["snapshot"]["team_id"])


def step(root, cli, hold, snapshot):
    """One bounded iteration, including recovery after process replacement."""
    with locked(root) as draft:
        require(read(root / "activated") == digest(encode(draft))
                and draft["hold"] == hold and draft["snapshot"] == snapshot
                and not (root / "cancelled").exists(), "Source changed")
        with closing(Host(root / "operator", cli=cli)) as host:
            if not (root / "generation").exists():
                initialize(root, draft, host)
            generation = read(root / "generation")
            require(host.generation == generation, "Replaced installation")
            result = root / "proof"
            if not result.exists():
                require(host.active(generation) == {"digest": hold["program"]}, "Inactive operator")
                with (host.state_dir / "checkpoint").open("rb") as checkpoint:
                    require(checkpoint.read(1025) == encode(draft["case"]), "Changed case")
                reply = host.step()
                host.pump()
                require(reply != {"status": "blocked"}, "Review blocked. Inspect the operator journal.")
                if reply == {"status": "waiting"}:
                    return None
                evidence = proof.verify(host, generation, draft["case"])
                require(reply == {k: evidence[k] for k in ("result", "verdict")}
                        and evidence["program_digest"] == hold["program"], "Unverified decision")
                record(result, dict(evidence=evidence, source=digest(encode(draft))))
            # A crash while closing the owner must resume closure, never work.
            saved = read(result)
            answer = saved["evidence"]
            n = answer["result"]
            require(saved["source"] == digest(encode(draft))
                    and type(n) is int and 0 <= n < 2**32
                    and answer["case_digest"] == digest(encode(draft["case"]))
                    and answer["verdict"] == ("accept" if n == draft["case"]["reported"] else "return")
                    and answer["generation"] == generation and answer["nonce"] == hold["transfer"]
                    and answer["machine"] == draft["review"]["targets"][0]["machine"]
                    and answer["program_digest"] == hold["program"], "Stale result")
            host.remove()
            rows = host.audit(limit=3)
            decisions = host.control(limit=4)
            require([(d["action"], d["outcome"]) for d in decisions] ==
                    [("install", "approved"), ("revoke", "confirmed"), ("remove", "confirmed")]
                    and all(d["generation"] == generation for d in decisions)
                    and len(rows) == 2 and all(r["state"] == "confirmed" and r["generation"] == generation
                                               and r["program_digest"] == hold["program"]
                                               and r["machine"] == answer["machine"] for r in rows)
                    and rows[0]["op"] == "start" and rows[1]["op"] == "send"
                    and rows[0]["digest"] == answer["start_digest"] and rows[1]["digest"] == answer["digest"]
                    and rows[1]["delivery"] == answer["delivery"] == "submitted"
                    and rows[0]["request"] == answer["launch"] and rows[1]["request"] == answer["request"]
                    and rows[1]["result"] == answer["result"]
                    and rows[1]["wire_digest"] == answer["wire_digest"], "Missing closure or receipts")
            return answer


def release(hold, team, answer=None):
    """Make exact replays reuse the same native request, even after a lost reply."""
    transfer = hold["transfer"]
    if answer is not None:
        require(answer["nonce"] == transfer and answer["program_digest"] == hold["program"],
                "Unrelated review")
    return dict(team=team, expected_revision=hold["revision"], node=hold["node"],
                request_id=str(uuid.uuid5(uuid.UUID(transfer), "return" if answer else "discard")),
                transfer=transfer, receipt=answer["request"] if answer else None,
                note=f"Recommendation {answer['verdict']}. Worker result {answer['result']}." if answer else "")
