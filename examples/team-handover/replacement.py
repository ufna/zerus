"""Trusted adapter for a single advisory choice. Only Teams can apply the command."""

from contextlib import closing
from copy import deepcopy
import fcntl
import hmac
from pathlib import Path
import re
import secrets
import tempfile
import uuid

from bridge import digest, encode, read, record, require
from proof import _hex, _uuid
from scripts.extensions.provider_lab import channel


PROGRAM = Path(__file__).with_name("select_worker.py")


def _member(value):
    return isinstance(value, str) and re.fullmatch("[a-z0-9][a-z0-9_-]{0,63}", value)


def _draft(snapshot):
    s = snapshot
    require(type(s) is dict and set(s) == {"team", "expected_revision", "node", "task",
                                          "history_revision", "attempt", "member", "candidates"}
            and _uuid(s["team"]) and _uuid(s["attempt"], 4) and _hex(s["history_revision"])
            and type(s["expected_revision"]) is int and 0 < s["expected_revision"] < 2**63
            and type(s["node"]) is int and 0 < s["node"] < 2**32, "Invalid source")
    task = s["task"]
    require(type(task) is dict and set(task) == {"project", "uuid"} and _uuid(task["uuid"])
            and isinstance(task["project"], str) and task["project"].strip()
            and task["project"].isprintable() and len(task["project"].encode()) <= 256, "Invalid task")
    options = s["candidates"]
    require(_member(s["member"]) and type(options) is list and 1 <= len(options) <= 200
            and all(map(_member, options)) and len(set(options)) == len(options)
            and s["member"] not in options, "Invalid alternatives")
    with PROGRAM.open("rb") as source:
        code = source.read(65537)
    require(0 < len(code) <= 65536, "Invalid selector")
    return dict(schema=1, program=digest(code), scope=digest(encode(snapshot)))


def stage(root, snapshot):
    """Keep the returned approval token outside the private draft and guest."""
    draft = _draft(snapshot)
    approval = secrets.token_hex(32)
    root.mkdir(mode=0o700)
    record(root / "draft", _sealed(approval, draft))
    return approval


def _sealed(approval, value):
    mac = hmac.digest(bytes.fromhex(approval), encode(value), "sha256").hex()
    return dict(value=value, mac=mac)


class _NoCalls:
    def __init__(self, election, program):
        self.election, self.program = election, program

    def active(self, generation):
        if generation == self.election:
            return {"digest": self.program}

    def connect(self, generation):
        def refuse(request):
            raise channel.ProtocolError("The selector has no host operations")
        return refuse


def _run(program, event):
    # Mount only disposable state. The approval, source and mapping stay outside.
    host = _NoCalls(event["election"], program)
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp)
        state = work / "state"
        state.mkdir(mode=0o700)
        record(state / "checkpoint", event)
        with closing(channel.Worker(host, work, host.election, PROGRAM, isolate=True, state_dir=state)) as worker:
            return worker.step(host, [])


def choose(root, snapshot, approval):
    """Revalidate even a recovered choice and return the same unsubmitted request."""
    snapshot = deepcopy(snapshot)
    draft = _draft(snapshot)
    require(_hex(approval), "Missing approval")
    raw = encode(_sealed(approval, draft))
    with (root / "draft").open("rb") as saved:
        fcntl.flock(saved, fcntl.LOCK_EX | fcntl.LOCK_NB)
        require(hmac.compare_digest(saved.read(len(raw) + 1), raw), "Draft changed")
        election = digest(encode(draft))[:32]
        members = {digest(encode([draft["scope"], m]))[:32]: m for m in snapshot["candidates"]}
        require(len(members) == len(snapshot["candidates"]), "Ambiguous handles")
        path = root / "choice"
        cached = path.exists()
        if cached:
            receipt = read(path)
            reply = receipt.get("value") if type(receipt) is dict else None
        else:
            reply = _run(draft["program"], dict(election=election, options=list(members)))
        # Selection policy belongs to the guest. The caller pins the chosen
        # handle with the original approval before any command can leave.
        error = "Choice changed" if cached else "Unexpected choice"
        require(type(reply) is dict and set(reply) == {"election", "choice"} and reply["election"] == election
                and _hex(reply["choice"], 32) and reply["choice"] in members, error)
        sealed = _sealed(approval, reply)
        if not cached:
            with (root / "draft").open("rb") as current:
                require(hmac.compare_digest(current.read(len(raw) + 1), raw), "Draft changed")
            record(path, sealed)
        expected = encode(sealed)
        with path.open("rb") as choice:
            require(hmac.compare_digest(choice.read(len(expected) + 1), expected), "Choice changed")
        command = {k: v for k, v in snapshot.items() if k not in ("member", "candidates")}
        command.update(from_member=snapshot["member"], member=members[reply["choice"]], reason="Replace unavailable worker")
        request = uuid.uuid5(uuid.UUID(snapshot["attempt"]), "replacement/" + election)
        return dict(command, request_id=str(request))
