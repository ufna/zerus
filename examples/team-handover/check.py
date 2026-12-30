"""One independent arithmetic check using the four session/1 calls."""

from hashlib import sha256
import json
import os
import re
import uuid


def _unique(pairs):
    value = dict(pairs)
    if len(value) != len(pairs):
        raise ValueError("Duplicate case field")
    return value


def _case(path):
    with path.open("rb") as source:
        raw = source.read(1025)
    if len(raw) > 1024:
        raise ValueError("Oversized case")
    case = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique)
    if (type(case) is not dict or set(case) != {"nonce", "left", "right", "reported"}
            or not isinstance(case["nonce"], str)
            or any(type(case[k]) is not int or not 0 <= case[k] < 2**32 for k in ("left", "right", "reported"))
            or case["left"] > 0xffffffff - case["right"]):
        raise ValueError("Invalid case")
    nonce = uuid.UUID(case["nonce"])
    if nonce.version != 4 or str(nonce) != case["nonce"]:
        raise ValueError("Invalid handover nonce")
    return case


def _encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def _poll(path, call, case, op, **fields):
    # Bind even the undisclosed reported value to this particular operation.
    request = dict(op=op, id=sha256(_encode([op, case])).hexdigest(), **fields)
    marker = path.with_suffix("." + op)
    body = _encode(request)
    if marker.exists():
        with marker.open("rb") as stored:
            if stored.read(len(body) + 1) != body:
                raise ValueError("Changed reservation")
        return call(dict(op="receipt", request=request))

    # Consume the only dispatch opportunity before crossing the port. A torn
    # marker or a missing receipt on restart must never cause another offer.
    with marker.open("xb") as stored:
        stored.write(body)
        stored.flush()
        os.fsync(stored.fileno())
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)
    reply = call(dict(op="receipt", request=request))
    if reply == {"status": "absent"}:
        call(request)
        # Always read the receipt next step, even for an immediate confirmation.
        return {"status": "unknown"}
    return reply


def _handle(value):
    return isinstance(value, str) and re.fullmatch("[a-f0-9]{32}", value)


def native_step(path, call):
    waiting = {"status": "waiting"}
    blocked = {"status": "blocked"}
    try:
        case = _case(path)
        targets = call({"op": "targets"}).get("targets")
        if type(targets) is not list or len(targets) != 1 or not _handle(targets[0]):
            return blocked
        start = _poll(path, call, case, "start", target=targets[0])
        if start == {"status": "unknown"}:
            return waiting
        if (start.get("status") != "confirmed" or set(start) != {"status", "session"}
                or not _handle(start["session"])):
            return blocked
        answer = _poll(path, call, case, "send", session=start["session"],
                       text=f"Add {case['left']} and {case['right']}")
        if answer == {"status": "unknown"} or answer == {"status": "confirmed"}:
            return waiting
        result = answer.get("result")
        if (answer.get("status") != "confirmed" or set(answer) != {"status", "result"}
                or type(result) is not int or not 0 <= result < 2**32):
            return blocked
        return dict(verdict="accept" if result == case["reported"] else "return", result=result)
    except (ValueError, FileNotFoundError, RecursionError):
        return blocked
