"""A bounded dependency queue driven solely by session/1 receipts."""

from hashlib import sha256
import json
import os
import re
import uuid


def _require(condition):
    if not condition:
        raise ValueError("Invalid queue or receipt")


def _unique(items):
    obj = dict(items)
    _require(len(obj) == len(items))
    return obj


def _read(path, limit):
    with path.open("rb") as source:
        data = source.read(limit + 1)
    _require(len(data) <= limit)
    return json.loads(data.decode("utf-8"), object_pairs_hook=_unique)


def _encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def _save(path, state):
    # The worker holds the state-directory lock for this entire step.
    data = _encode(state)
    _require(len(data) <= 8192)
    pending = path.with_suffix(".next")
    with pending.open("wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(pending, path)
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def _node(value):
    return type(value) is int and 0 < value < 2**32


def _order(case):
    _require(type(case) is dict and set(case) == {"nonce", "jobs", "limit"}
             and isinstance(case["nonce"], str))
    nonce = uuid.UUID(case["nonce"])
    _require(nonce.version == 4 and str(nonce) == case["nonce"])
    jobs = case["jobs"]
    _require(type(jobs) is list and type(case["limit"]) is int and 1 <= case["limit"] <= len(jobs) <= 16)
    for job in jobs:
        _require(type(job) is dict and set(job) == {"node", "add", "deps"} and _node(job["node"])
                 and type(job["add"]) is int and 1 <= job["add"] <= 9999
                 and type(job["deps"]) is list and all(map(_node, job["deps"]))
                 and len(set(job["deps"])) == len(job["deps"]))
    # Check the whole graph, including any suffix we will give back. A missing
    # predecessor, duplicate node or cycle prevents a complete ordering.
    ordered, seen = [], set()
    for _ in jobs:
        job = next((j for j in jobs if j["node"] not in seen and seen.issuperset(j["deps"])), None)
        _require(job is not None)
        ordered.append(job)
        seen.add(job["node"])
    return ordered[:case["limit"]]


def _handle(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{32}", value)


def _schedule(case, jobs, targets):
    def effect(op, key, **fields):
        return dict(op=op, id=sha256(_encode([op, case, key])).hexdigest(), **fields)

    sessions, results = [], {}
    for position, job in enumerate(jobs):
        index = position % len(targets)
        if index == len(sessions):
            start = yield effect("start", index, target=targets[index])
            _require(type(start) is dict and set(start) == {"status", "session"}
                     and start["status"] == "confirmed" and _handle(start["session"])
                     and start["session"] not in sessions)
            sessions.append(start["session"])
        node, add = job["node"], job["add"]
        left = sum(results[dep] for dep in job["deps"])
        _require(left + add < 2**32)
        sent = yield effect("send", node, session=sessions[index], text=f"Add {left} and {add}")
        _require(type(sent) is dict and set(sent) == {"status", "result"}
                 and sent["status"] == "confirmed" and type(sent["result"]) is int
                 and sent["result"] == left + add)
        results[node] = sent["result"]
    yield dict(status="ready", completed=[dict(node=n, result=r) for n, r in results.items()],
               remaining=[j["node"] for j in case["jobs"] if j["node"] not in results])


def native_step(path, call):
    """Replay confirmed pairs locally, then poll a single outstanding effect."""
    waiting = {"status": "waiting"}
    try:
        case = _read(path, 4096)
        jobs = _order(case)
        reply = call({"op": "targets"})
        _require(type(reply) is dict and set(reply) == {"targets"})
        targets = reply["targets"]
        _require(type(targets) is list and 1 <= len(targets) <= 2 and all(map(_handle, targets))
                 and len(set(targets)) == len(targets))
        journal = path.with_suffix(".receipts")
        binding = sha256(_encode([case, targets])).hexdigest()
        state = (_read(journal, 8192) if journal.exists()
                 else dict(binding=binding, done=[], pending=None))
        _require(type(state) is dict and set(state) == {"binding", "done", "pending"}
                 and state["binding"] == binding and type(state["done"]) is list and len(state["done"]) <= 18)
        schedule = _schedule(case, jobs, targets)
        request = next(schedule)
        for pair in state["done"]:
            _require("op" in request and type(pair) is list and len(pair) == 2 and pair[0] == request)
            request = schedule.send(pair[1])
        pending = state["pending"]
        if "status" in request:
            _require(pending is None)
            return request
        if pending is None:
            state["pending"] = pending = dict(request=request, offered=False)
            _save(journal, state)
        _require(type(pending) is dict and set(pending) == {"request", "offered"}
                 and pending["request"] == request and type(pending["offered"]) is bool)
        receipt = call(dict(op="receipt", request=request))
        if receipt == {"status": "absent"}:
            # A crash before admission can leave only the prepared request.
            # The operator reserves its exact ID/body before any native work.
            _require(not pending["offered"])
            response = call(request)
            pending["offered"] = True
            _save(journal, state)
            _require(type(response) is dict and response.get("status") in ("unknown", "confirmed"))
            return waiting
        if receipt == {"status": "unknown"} or (request["op"] == "send" and receipt == {"status": "confirmed"}):
            if not pending["offered"]:
                pending["offered"] = True
                _save(journal, state)
            return waiting
        following = schedule.send(receipt)
        state["done"].append([request, receipt])
        state["pending"] = None
        _save(journal, state)
        return following if "status" in following else waiting
    except (ValueError, RecursionError, FileNotFoundError):
        return {"status": "blocked"}
