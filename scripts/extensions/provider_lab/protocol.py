"""Request validation and wire identifiers shared by operators and the simulator."""

import re
import secrets


EFFECTS = ("start", "send", "interrupt")


FIELDS = {
    "targets": (), "snapshot": (), "events": ("after",),
    "start": ("id", "target"), "send": ("id", "session", "text"),
    "interrupt": ("id", "session", "expected"),
}


def opaque():
    return secrets.token_hex(16)


def valid_id(value):
    return isinstance(value, str) and re.fullmatch(r"[a-z0-9.-]{1,64}", value)


def refused(reason):
    return {"status": "refused", "reason": reason}


def valid_request(req, *, text_bytes=256):
    if not isinstance(req, dict):
        return False
    # Unwrap once. A receipt must describe a complete effect, never another read.
    if req.get("op") == "receipt":
        if set(req) != {"op", "request"}:
            return False
        req = req["request"]
        if not isinstance(req, dict) or req.get("op") not in EFFECTS:
            return False
    op = req.get("op")
    if not isinstance(op, str) or op not in FIELDS or set(req) != {"op", *FIELDS[op]}:
        return False
    for key in FIELDS[op]:
        value = req[key]
        if key == "after":
            if type(value) is not int or not 0 <= value < 2**63:
                return False
        elif key in ("id", "expected"):
            if not valid_id(value):
                return False
        elif key == "text":
            if not isinstance(value, str) or not 0 < len(value) <= text_bytes:
                return False
            try:
                if len(value.encode()) > text_bytes:
                    return False
            except UnicodeEncodeError:
                return False
        elif not isinstance(value, str) or not re.fullmatch("[0-9a-f]{32}", value):
            return False
    return True
