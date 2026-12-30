"""Trusted release checks for the two example schedulers, outside the guest.

Run with one controller and no concurrent writers. Check the original and
the copied checkpoint before letting the next program take its first step.
"""
from hashlib import sha256
import json
import os
from pathlib import Path
import stat


def build(path, policy):
    if policy not in ("first", "last"):
        raise ValueError("Unknown selector")
    folder = Path(__file__).parent
    body = (folder / "relay_team.py").read_bytes() + b"\n" + (folder / (policy + "_ready.py")).read_bytes()
    with path.open("xb") as output:
        output.write(body)
    return path, sha256(body).hexdigest()


def _check(condition):
    if not condition:
        raise ValueError("Checkpoint does not match the operator ledger")


def _bytes(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def verify(host, approved, *, draining=False):
    """Match the exact ordered prefix, including one possibly unread send.

    approved maps policy names to the independently pinned program digests.
    No untrusted source is imported and the port is used only for receipts.
    """
    generation = host.generation
    identity = host.active(generation)
    _check(identity and identity["digest"] in approved.values())
    directory = os.open(host.state_dir, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fd = os.open("checkpoint", os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=directory)
        with os.fdopen(fd, "rb") as stream:
            info = os.fstat(fd)
            _check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= 4096)
            raw = stream.read(4097)
    finally:
        os.close(directory)
    state = json.loads(raw)
    _check(_bytes(state) == raw and len(raw) <= 4096 and type(state) is dict
           and set(state) == {"schema", "targets", "history"} and type(state["schema"]) is int
           and state["schema"] == 1 and state["targets"] == list(host.targets))
    history = state["history"]
    rows = host.audit(limit=11)
    _check(type(history) is list and 2 <= len(history) == len(rows) <= 10)
    port = host.connect(generation)
    for position, (item, row) in enumerate(zip(history, rows)):
        _check(type(item) is dict and set(item) == {"policy", "request", "reply"}
               and item["policy"] in ("first", "last") and approved[item["policy"]] == row["program_digest"])
        request = item["request"]
        _check(type(request) is dict and row["state"] == "confirmed"
               and row["op"] == ("start" if position < 2 else "send")
               and sha256(_bytes(request)).hexdigest() == row["digest"])
        actual = port({"op": "receipt", "request": request})
        _check(actual.get("status") == "confirmed")
        if item["reply"] is None:
            # The operator drains the last send before cutover. The successor
            # reads it by the saved request before making another choice.
            _check(position == len(rows) - 1 and row["op"] == "send")
        else:
            _check(_bytes(item["reply"]) == _bytes(actual))
        if row["op"] == "send":
            _check(type(actual.get("result")) is int or (draining and item["reply"] is None))
    _check(host.active(generation) == identity)
    return raw
