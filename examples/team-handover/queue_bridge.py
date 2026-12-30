"""Trusted operator of a disposable arithmetic queue. Only scheduler.py runs as a guest."""

from contextlib import closing
from pathlib import Path
import re
import uuid

import bridge
from bridge import Host, digest, encode, locked, read, record, require
import queue_proof

PROGRAM = Path(__file__).with_name("scheduler.py")
PACKAGE = "example.queue"


def project(hold, snapshot, limit):
    """Project only the operand and edges. Keep task text, keys and history private."""
    items = hold["items"]
    team = snapshot["team"]
    require(1 <= len(items) <= 16 and len(snapshot["tasks"]) == len(items)
            and snapshot["team_id"] == team["id"] and team["project"] == snapshot["project"]
            and team["status"] == "paused" and hold["revision"] == team["revision"]
            and hold["program"] == digest(PROGRAM.read_bytes()), "Wrong queue transfer")
    tasks = {d["uuid"]: d for d in snapshot["tasks"]}
    require(len(tasks) == len(items) == len({p["task"]["uuid"] for p in items}), "Repeated source")
    jobs = []
    for pin in items:
        task = tasks.get(pin["task"]["uuid"])
        require(task and task["project"] == pin["task"]["project"] == team["project"]
                and task["history_revision"] == pin["history_revision"] and task["stage"] == "todo"
                and task["team"]["team"] == team["id"] and task["team"]["home"] == team["home"]
                and not task.get("cancelled_at") and task["writable"] is True,
                "Unrelated or stale task")
        title = re.fullmatch(r"Add ([1-9][0-9]{0,3})", task["title"])
        require(title and task["text"] == "Add this value to the results of its dependencies."
                and not task.get("attachments"), "Unexpected exercise")
        jobs.append(dict(node=pin["node"], add=int(title[1]), deps=pin["deps"]))
    return queue_proof.validate_case(dict(nonce=hold["transfer"], jobs=jobs, limit=limit))


def stage(root, hold, snapshot, targets, expires, limit):
    """One explicit budget, including the first launch on each participating target."""
    case = project(hold, snapshot, limit)
    require(1 <= len(targets) <= min(limit, 2) and all(len(t["slots"]) == 1 for t in targets),
            "Wrong number of worker slots")
    budget = limit + len(targets)
    scope = str(uuid.uuid5(uuid.UUID(snapshot["team_id"]), snapshot["project"]))
    review = dict(package=PACKAGE, project=scope, sha256=hold["program"], expires=expires,
                  limit=budget, per_hour=budget, targets=targets)
    root.mkdir(mode=0o700)
    draft = dict(hold=hold, snapshot=snapshot, case=case, review=review)
    record(root / "draft", draft)
    return digest(encode(draft))


def activate(root, cli, hold, snapshot, approval):
    """The operator keeps the approved digest outside the writable draft."""
    require(isinstance(approval, str) and len(approval) == 64, "Missing approval")
    bridge.activate_program(root, cli, hold, snapshot, PROGRAM, PACKAGE, approval)


def _handback(hold, team, evidence=None):
    results = []
    if evidence:
        receipts = [row["request"] for row in evidence["records"] if row["op"] == "send"]
        for job, receipt in zip(evidence["completed"], receipts, strict=True):
            results.append(dict(node=job["node"], receipt=receipt, note=f"Result {job['result']}"))
    transfer = hold["transfer"]
    return dict(team=team, transfer=transfer, expected_revision=hold["revision"], results=results,
                request_id=str(uuid.uuid5(uuid.UUID(transfer), "return" if evidence else "discard")))


def abandon(root, cli):
    """Stop admissions and preserve every borrowed item for manual reconciliation."""
    return bridge.abandon_program(root, cli, _handback)


def step(root, cli, hold, snapshot):
    """Read the exact receipts again after an interrupted return. Never redrive a send."""
    with locked(root) as draft:
        approved = digest(encode(draft))
        require(read(root / "activated") == approved
                and draft["review"]["package"] == PACKAGE
                and encode(draft["hold"]) == encode(hold) and encode(draft["snapshot"]) == encode(snapshot)
                and not (root / "cancelled").exists(), "Source changed")
        case = draft["case"]
        with closing(Host(root / "operator", cli=cli)) as host:
            if not (root / "generation").exists():
                bridge.initialize(root, draft, host)
            generation = read(root / "generation")
            require(host.generation == generation, "Replaced installation")
            result = root / "proof"
            if not result.exists():
                require(host.active(generation) == {"digest": hold["program"]}, "Inactive operator")
                with (host.state_dir / "checkpoint").open("rb") as checkpoint:
                    require(checkpoint.read(4097) == encode(case), "Changed exercise")
                reply = host.step()
                if reply == {"status": "waiting"}:
                    host.pump()
                    return None
                require(reply.get("status") == "ready", "Scheduler blocked. Inspect the operator journal.")
                evidence = queue_proof.verify(host, generation, case)
                expected = dict(status="ready", completed=evidence["completed"], remaining=evidence["remaining"])
                require(encode(reply) == encode(expected) and evidence["program_digest"] == hold["program"],
                        "Unverified handback")
                record(result, dict(evidence=evidence, source=approved))
            saved = read(result)
            require(saved["source"] == approved, "Changed approval")
            host.remove()
            evidence = saved["evidence"]
            queue_proof.verify_closed(host, generation, case, evidence)
            require(evidence["program_digest"] == hold["program"], "Wrong module")
            return _handback(hold, snapshot["team_id"], evidence)
