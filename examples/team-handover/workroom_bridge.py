"""Take an exact Teams loan through the public Workroom board and session ports.

Only the executable approved at review is loaded in the sandbox. This
trusted controller owns the private, inert source history and return path.
"""

from contextlib import closing
import time
import uuid

from bridge import Host, digest, encode, locked, read, record, require
from scripts.extensions.provider_lab.session_views import SessionViews
import workroom_proof
from workroom_plan import PACKAGE, PROGRAM, check_members, check_source, hold_for, instructions

PAGE = dict(provider=PACKAGE, surface="page", selection=None)


def _once(path, value):
    if path.exists():
        require(encode(read(path)) == encode(value), "Mismatched transfer record.")
    else:
        record(path, value)


def _command(root, display, name, action, **args):
    """Persist the offer before use. After a lost answer read only its outcome."""
    done = root / (name + "-done")
    intent = root / name
    body = dict(**PAGE, id=action, **args)
    if intent.exists():
        saved = read(intent)
        token = saved["token"]
        require(saved == dict(body, token=token), "Unexpected board command.")
        if done.exists():
            return _once(done, digest(encode(saved)))
        reply = display.request(dict(op="outcome", token=token, **PAGE))
    else:
        require(not done.exists(), "Missing board command.")
        offer = display.request(dict(op="view", **PAGE))
        require("unresolved" not in offer and action in [a["id"] for a in offer["view"]["actions"]],
                "Board cannot accept this action.")
        saved = dict(body, token=offer["token"])
        record(intent, saved)
        reply = display.request(dict(op="command", **saved))
    require(reply == {"status": "applied"}, "Unconfirmed board command. Inspect before discarding.")
    record(done, digest(encode(saved)))


def _prerequisites(root, case, rows, *, admitting=False):
    """Reservation order alone cannot show when the reviewer actually answered.

    Record the exact positive receipts observed before a dependent send can
    cross the controller. Check them against the final independent replay.
    """
    jobs = case["jobs"]
    positions = {job["node"]: i for i, job in enumerate(jobs, 1)}
    accepted = {}
    for row in rows:
        key = row["id"]
        if key.startswith("review-") and row["state"] == "confirmed" and row["result"] == 1:
            accepted[int(key.split("-")[1])] = row["request"]
        if not key.startswith(("work-", "verify-")):
            continue
        kind, index, _ = key.split("-")
        n = int(index)
        require(1 <= n <= len(jobs), "Unknown assignment.")
        needs = (range(1, len(jobs) + 1) if kind == "verify" else
                 [positions[v] for v in jobs[n - 1]["deps"]])
        if not needs:
            continue
        require(all(p in accepted for p in needs), "Outstanding prerequisites.")
        witness = dict(request=row["request"], generation=row["generation"],
                       approvals=[accepted[p] for p in needs])
        path = root / f"ready-{row['seq']}"
        if admitting and row["state"] == "reserved":
            _once(path, witness)
        else:
            _once_existing(path, witness)


def _advance(root, host, case, fresh):
    display = SessionViews([host])
    if not (root / "resume-done").exists():
        require(not host.audit(limit=1), "Lost startup evidence.")
        for i, line in enumerate(instructions(case), 1):
            _command(root, display, f"add-{i}", "add", value=line)
        _command(root, display, "resume", "resume")

    if (root / "verify").exists():
        _command(root, display, "verify", "verify")
    result = host.step()
    if not result["idle"]:
        # Only reserved rows can start a session or send input. Polling a
        # receipt for a slow agent should never rescan every task document.
        rows = host.audit()
        reserved = any(row["state"] == "reserved" for row in rows)
        if result.get("status") == "blocked":
            require(set(result["pending"]).issubset(row["id"] for row in rows),
                    "Missing operator receipt. Inspect the work before discarding.")
        if reserved:
            fresh()
            _prerequisites(root, case, rows, admitting=True)
        host.pump()
        return None
    size = len(case["jobs"])
    require(result["status"] == "done" and result["completed"] == result["total"] == size,
            "A task is blocked. Inspect the work before discarding.")
    if not (root / "verify").exists():
        _command(root, display, "verify", "verify")
        return None
    evidence = workroom_proof.verify(host, host.generation, case)
    _prerequisites(root, case, evidence["records"])
    return evidence


def _open(root, cli, draft, source_digest):
    review = draft["review"]
    captured = root / "generation"
    directory = root / "operator"
    if not captured.exists():
        # No enrollment occurs until its generation and inputs are durable.
        # If interrupted in prepare, the owner can still discard the loan.
        require(not directory.exists(), "Incomplete preparation. Discard this loan.")
        with closing(Host.prepare(directory, PROGRAM, review, cli=cli)) as host:
            record(captured, dict(source=source_digest, generation=host.generation))
    return Host(directory, cli=cli)


def _check_host(root, host, draft, source_digest):
    _once_existing(root / "generation", dict(source=source_digest, generation=host.generation))
    review = draft["review"]
    approval, = host.control(limit=1)
    require(approval["action"] == "install" and approval["outcome"] == "approved"
            and approval["generation"] == host.generation and approval["budget"] == review["limit"]
            and approval["program_digest"] == review["sha256"]
            and approval["project"] == review["project"] and approval["package"] == PACKAGE
            and approval["expires"] == review["expires"]
            and encode(list(host.targets.values())) == encode(review["targets"]),
            "Unexpected installation.")


def _once_existing(path, value):
    require(path.is_file() and encode(read(path)) == encode(value), "Missing or changed transfer record.")


def _settled(row):
    if row["op"] == "send":
        if row["delivery"] == "unknown":
            return False
        if row["delivery"] == "submitted":
            return row["state"] == "confirmed" and row["result"] is not None
    return row["state"] in ("refused", "reserved") or (
        row["op"] == "start" and row["state"] == "confirmed")


def _fence(root, host, draft, *, discard=False):
    """Revoke before checking delivery. Never pump a reserved row during handback."""
    host.revoke()
    rows = host.audit(limit=draft["review"]["limit"] + 1)
    require(len(rows) <= draft["review"]["limit"], "Unexpected effect count.")
    outstanding = [row["request"] for row in rows if not _settled(row)]
    if "members" not in draft:
        return outstanding
    # A recovered terminal receipt can precede settlement of its matching
    # owner admission. Ask for the exact action while we still have the key.
    # The native reclaim operation independently checks for unresolved work.
    path = root / "member-release"
    captured = dict(generation=host.generation, audit=digest(encode(rows)))
    if path.exists():
        inactive = read(path)["inactive"]
        _once_existing(path, dict(captured, inactive=inactive))
        require(discard or not inactive, "Unverified member delivery.")
        return list(dict.fromkeys(outstanding + inactive))
    pins = [t["slots"][0]["existing"] for t in draft["review"]["targets"]]
    by_name = {pin["name"]: pin for pin in pins}
    inactive = []
    for row in rows:
        if row["state"] != "unknown" and not row["wire_digest"]:
            continue
        reply = host.closed_action(row["request"])
        # Only the executing owner can verify the original sender is gone
        # and the grace period elapsed. The outcome itself remains unknown.
        if (discard and row["op"] == "send" and reply == {"status": "unknown", "inactive": True}
                and reply["inactive"] is True):
            inactive.append(row["request"])
            continue
        if row["delivery"] != "submitted" and reply in (
                {"status": "absent"}, {"status": "refused"},
                {"status": "not_offered", "proof": "native_input_lock"}):
            continue
        if row["op"] == "start":
            require(1 <= row["seq"] <= len(pins) and reply == dict(
                    status="attached", owner=row["machine"], request=row["request"], origin=pins[row["seq"] - 1]),
                    "Unresolved member attachment. Keep this transfer and retry the same decision.")
        else:
            pin = by_name.get(row["name"])
            require(pin and reply.get("status") == "submitted" and reply.get("transport") == "terminal"
                    and reply.get("request_id") == row["request"] and reply.get("digest") == row["wire_digest"]
                    and all(reply.get(k) == pin[k] for k in ("name", "run_id", "conversation_id")),
                    "Unresolved member delivery. Keep this transfer and retry the same decision.")
    record(path, dict(captured, inactive=inactive))
    return list(dict.fromkeys(outstanding + inactive))


def _discard(root, cli, draft, source_digest):
    if not (root / "generation").exists():
        require(not any((root / key).exists() for key in ("resume", "proof", "enrolling")),
                "Missing installation evidence.")
        return
    with closing(Host(root / "operator", cli=cli)) as host:
        _check_host(root, host, draft, source_digest)
        outstanding = _fence(root, host, draft, discard=True)
        if outstanding:
            # All owners are fenced. Preserve uncertain deliveries for investigation.
            # Discard returns no credit and the person hold protects every item.
            _once(root / "unsettled", outstanding)
        else:
            host.remove()


def _return(draft, evidence):
    park = draft["park"]
    transfer = park["request_id"]
    results = [] if evidence is None else [
        dict(node=item["node"], receipt=item["receipt"], note=f"Workroom #{number} verified")
        for number, item in enumerate(evidence["completed"], 1)]
    return dict(team=park["team"], transfer=transfer, expected_revision=park["expected_revision"] + 1,
                request_id=str(uuid.uuid5(uuid.UUID(transfer), "return" if results else "discard")),
                results=results)


def _summary(root, request):
    result = dict(status="returned" if request["results"] else "discarded", transfer=request["transfer"],
                  results=len(request["results"]), revision=request["expected_revision"] + 1)
    if (root / "unsettled").exists():
        result.update(status="held-for-review", uncertain=read(root / "unsettled"))
    return result


def closed_result(root, draft):
    """Check the local terminal record. This check issues no owner requests."""
    fingerprint = digest(encode(draft))
    _once_existing(root / "approved", fingerprint)
    evidence = None
    if read(root / "closed")["status"] == "returned":
        saved = read(root / "proof")
        evidence = saved["evidence"]
        require(saved["source"] == fingerprint
                and evidence["program_digest"] == draft["review"]["sha256"]
                and [item["node"] for item in evidence["completed"]]
                    == [job["node"] for job in draft["case"]["jobs"]], "Invalid recorded decision.")
    else:
        _once_existing(root / "discarding", fingerprint)
    request = _return(draft, evidence)
    _once_existing(root / ("return" if evidence else "discard-return"), request)
    result = _summary(root, request)
    _once_existing(root / "closed", result)
    return result


def _close(root, source, draft, evidence):
    request = _return(draft, evidence)
    _once(root / ("return" if evidence else "discard-return"), request)
    result = _summary(root, request)
    if not (root / "closed").exists():
        # Only the native team's idempotent request can be repeated after
        # this point. It knows the actor, full body and expected revision.
        source.reclaim(request)
        record(root / "closed", result)
    _once_existing(root / "closed", result)
    return result


def _positive_won(root, source):
    # A timed-out handback can finish after the operator has decided to
    # discard. Only recover that exact original request on positive evidence.
    # The native replay checks caller, body and revision before we mark it done.
    if not (root / "return").exists():
        return False
    if (root / "closed").exists():
        return read(root / "closed")["status"] == "returned"
    return source.hold() is None and source.reclaimed(read(root / "return")["request_id"])


def _complete(root, host, draft, source_digest):
    saved = read(root / "proof")
    require(saved["source"] == source_digest
            and saved["evidence"]["program_digest"] == draft["review"]["sha256"], "Changed evidence.")
    if "members" in draft:
        require(not _fence(root, host, draft), "Unverified member delivery.")
    host.remove()
    workroom_proof.verify_closed(host, host.generation, draft["case"], saved["evidence"])
    _prerequisites(root, draft["case"], saved["evidence"]["records"])
    return saved["evidence"]


def step(root, cli, source, *, approval=None, discard=False):
    """One bounded advance, or a terminal return. Never replace a lost directory."""
    with locked(root) as draft:
        fingerprint = digest(encode(draft))
        approved = root / "approved"
        if approval is not None:
            require(approval == fingerprint, "The reviewed draft changed.")
        check_members(draft)
        if not approved.exists():
            require(not discard and approval == fingerprint and not (root / "parking").exists(),
                    "Review the draft and approve its exact digest first.")
            record(approved, fingerprint)
        _once_existing(approved, fingerprint)
        park = draft["park"]
        held = root / "held"
        if discard:
            # A late edit can invalidate a previously submitted return. A
            # distinct discard request may win only under the same native
            # reservation. Never replace a successful or absent transfer.
            if (root / "return").exists() and not (root / "discarding").exists():
                require(not (root / "closed").exists()
                        and encode(source.hold()) == encode(hold_for(park)),
                        "Recover the original handback instead.")
            _once(root / "discarding", fingerprint)
        if (root / "discarding").exists() and not _positive_won(root, source):
            _once_existing(root / "discarding", fingerprint)
            _discard(root, cli, draft, fingerprint)
            if not (root / "discard-return").exists():
                require(encode(source.hold()) == encode(hold_for(park)),
                        "No matching reservation. No handback issued.")
            return _close(root, source, draft, None)

        if not held.exists():
            require(not (root / "operator").exists(), "Missing reservation evidence.")
            current = source.read()
            if current["hold"] is None:
                require(encode(current["snapshot"]) == encode(draft["snapshot"]),
                        "Source changed before park.")
                require(digest(PROGRAM.read_bytes()) == park["program"]
                        and time.time() < draft["review"]["expires"], "Program changed or approval expired.")
                _once(root / "parking", fingerprint)
                source.park(park)
                current = source.read()
            _once_existing(root / "parking", fingerprint)
            check_source(draft, current)
            record(held, digest(encode(current)))

        def fresh():
            current = source.read()
            check_source(draft, current)
            _once_existing(held, digest(encode(current)))

        with closing(_open(root, cli, draft, fingerprint)) as host:
            _check_host(root, host, draft, fingerprint)
            proven = (root / "proof").exists()
            if not proven:
                require(not (root / "return").exists(), "Missing confirmed results.")
                if not host.active(host.generation):
                    fresh()
                    _once(root / "enrolling", host.generation)
                    host.enroll()
                    fresh()
            # The sole local owner must recognize this as an authorization
            # tied to the parked program, including after a lost grant reply.
            if "members" in draft and not host.program_pinned():
                host.revoke()
                raise ValueError("The owner did not pin the member transfer. Discard this loan.")
            if not proven:
                evidence = _advance(root, host, draft["case"], fresh)
                if evidence is None:
                    return {"status": "working"}
                require(evidence["program_digest"] == park["program"], "Different program.")
                record(root / "proof", dict(source=fingerprint, evidence=evidence))
            verified = _complete(root, host, draft, fingerprint)
        if not (root / "return").exists():
            fresh()
        return _close(root, source, draft, verified)
