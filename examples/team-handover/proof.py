"""Trusted verifier. Read the operator's receipts without loading the guest."""

from hashlib import sha256
import json
import re
import uuid


def _require(condition, reason):
    if not condition:
        raise ValueError(reason)


def _uuid(value, version=None):
    if not isinstance(value, str) or len(value) != 36:
        return False
    try:
        parsed = uuid.UUID(value)
    except ValueError:
        return False
    return parsed.int != 0 and str(parsed) == value and (version is None or parsed.version == version)


def _hex(value, size=64):
    return isinstance(value, str) and len(value) == size and re.fullmatch("[a-f0-9]+", value)


def _digest(value):
    return sha256(json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def validate_case(case):
    _require(type(case) is dict and set(case) == {"nonce", "left", "right", "reported"}
             and _uuid(case["nonce"], 4)
             and all(type(case[k]) is int and 0 <= case[k] < 2**32 for k in ("left", "right", "reported"))
             and case["left"] <= 0xffffffff - case["right"], "Invalid verification case")
    return case.copy()


def verify(host, generation, case):
    """Check one dedicated, still active installation against the trusted case."""
    case = validate_case(case)
    active = host.active(generation)
    _require(_uuid(generation, 4) and generation == host.generation and active
             and _hex(active.get("digest")), "Inactive verification")
    program = active["digest"]
    decisions = host.control(limit=2)
    _require(len(decisions) == 1 and decisions[0]["action"] == "install"
             and decisions[0]["outcome"] == "approved" and decisions[0]["budget"] == 2
             and decisions[0]["generation"] == generation and decisions[0]["program_digest"] == program,
             "Unexpected installation history")
    _require(len(host.targets) == 1, "Expected a single target")
    target, = host.targets
    destination = host.targets[target]
    machine = destination["machine"]
    _require(_hex(target, 32) and _uuid(machine) and len(destination["slots"]) == 1, "Invalid launch scope")

    # The port checks exact request bodies. Derive the handle from the start
    # receipt and the message from the frozen case, never from a guest report.
    port = host.connect(generation)
    start = dict(op="start", id=_digest(["start", case]), target=target)
    launched = port(dict(op="receipt", request=start))
    _require(launched.get("status") == "confirmed" and set(launched) == {"status", "session"}
             and _hex(launched["session"], 32), "Unverified start")
    send = dict(op="send", id=_digest(["send", case]), session=launched["session"],
                text=f"Add {case['left']} and {case['right']}")
    answer = port(dict(op="receipt", request=send))
    result = answer.get("result")
    _require(answer.get("status") == "confirmed" and set(answer) == {"status", "result"}
             and type(result) is int and 0 <= result < 2**32, "Unverified result")

    rows = host.audit(limit=3)
    _require(len(rows) == 2, "Unexpected number of effects")
    for row, body in zip(rows, (start, send)):
        _require(row["state"] == "confirmed" and row["id"] == body["id"] and row["op"] == body["op"]
                 and row["generation"] == generation and row["program_digest"] == program
                 and row["machine"] == machine and row["digest"] == _digest(body)
                 and _uuid(row["request"], 4), "Unverified effect")
    launch, message = rows
    _require(launch["request"] != message["request"] and launch["result"] is None
             and message["delivery"] == "submitted" and _hex(message["wire_digest"])
             and type(message["result"]) is int and message["result"] == result
             and host.active(generation) == active, "Unverified delivery")
    return dict(nonce=case["nonce"], generation=generation, machine=machine, launch=launch["request"],
                request=message["request"], program_digest=program, case_digest=_digest(case),
                start_digest=launch["digest"], digest=message["digest"], wire_digest=message["wire_digest"],
                delivery=message["delivery"], verdict="accept" if result == case["reported"] else "return",
                result=result)
