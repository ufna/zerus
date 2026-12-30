"""One private job ledger shared by two session/1 programs.

Append first_ready.py or last_ready.py to supply POLICY and choose(ready).
An update changes how the next job is picked. Already offered jobs, including
those still waiting for a receipt, retain their original bytes and worker.
"""

import json
import os
import re


API = {"groups": 1, "view": 1}
JOBS = {1: (19, ()), 2: (23, ()), 3: (7, (1, 2)), 4: (11, (1,)),
        5: (13, (2,)), 6: (17, (3, 5)), 7: (5, (6,)), 8: (24, (4, 7))}


def _check(valid):
    if not valid:
        raise ValueError("Invalid relay checkpoint or receipt")


def _encode(state):
    return json.dumps(state, sort_keys=True, separators=(",", ":")).encode()


def read_state(path):
    with path.open("rb") as source:
        data = source.read(4097)
    _check(len(data) <= 4096)
    state = json.loads(data)
    _check(_encode(state) == data)
    return state


def _save(path, state):
    # The worker owns the state directory's exclusive lease for this step.
    data = _encode(state)
    _check(len(data) <= 4096)
    temporary = path.with_suffix(".next")
    with temporary.open("wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def _handle(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{32}", value)


def _options(targets, sessions, results):
    if len(sessions) < 2:
        index = len(sessions)
        return {0: (dict(op="start", id=f"start-{index + 1}", target=targets[index]), None)}
    options = {}
    for node, (add, deps) in JOBS.items():
        if node not in results and all(dep in results for dep in deps):
            left = sum(results[dep] for dep in deps)
            request = dict(op="send", id=f"job-{node}", session=sessions[len(results) % 2],
                           text=f"Add {left} and {add}")
            options[node] = (request, left + add)
    return options


def _replay(state):
    # Check eligibility at the time of each choice. Never run today's policy
    # against decisions made by another scheduler.
    _check(type(state) is dict and set(state) == {"schema", "targets", "history"}
           and type(state["schema"]) is int and state["schema"] == 1)
    targets, history = state["targets"], state["history"]
    _check(type(targets) is list and len(targets) == 2 and all(map(_handle, targets))
           and targets[0] != targets[1] and type(history) is list and len(history) <= len(JOBS) + 2)
    sessions, results = [], {}
    for index, item in enumerate(history):
        _check(type(item) is dict and set(item) == {"policy", "request", "reply"}
               and item["policy"] in ("first", "last"))
        eligible = _options(targets, sessions, results)
        node = next((n for n, (request, _) in eligible.items() if request == item["request"]), None)
        _check(node is not None)
        reply = item["reply"]
        if reply is None:
            _check(index == len(history) - 1)
        elif node == 0:
            _check(type(reply) is dict and set(reply) == {"status", "session"}
                   and reply["status"] == "confirmed" and _handle(reply["session"])
                   and reply["session"] not in sessions)
            sessions.append(reply["session"])
        else:
            _check(type(reply) is dict and type(reply.get("result")) is int
                   and reply == dict(status="confirmed", result=eligible[node][1]))
            results[node] = reply["result"]
    return sessions, results


def _offer(path, call, state, sessions, results):
    history = state["history"]
    options = _options(state["targets"], sessions, results)
    if len(sessions) == 2:
        node = choose(list(options))
        start = history[len(results) % 2]
        _check(call(dict(op="receipt", request=start["request"])) == start["reply"])
    else:
        node = 0
    _check(type(node) is int and node in options)
    request = options[node][0]
    _check(call(dict(op="receipt", request=request)) == {"status": "absent"})
    # Persist the only submission opportunity before crossing the port.
    # A missing receipt after this point never permits retry.
    history.append(dict(policy=POLICY, request=request, reply=None))
    _save(path, state)
    response = call(request)
    _check(type(response) is dict and response.get("status") in ("confirmed", "unknown"))
    return request["id"]


def native_step(path, call):
    completed, pending = 0, None
    try:
        roster = call({"op": "targets"})
        _check(type(roster) is dict and set(roster) == {"targets"})
        state = (read_state(path) if path.exists()
                 else dict(schema=1, targets=roster["targets"], history=[]))
        sessions, results = _replay(state)
        _check(state["targets"] == roster["targets"])
        history = state["history"]
        completed = len(results)
        if history and history[-1]["reply"] is None:
            request = history[-1]["request"]
            pending = request["id"]
            reply = call(dict(op="receipt", request=request))
            if reply == {"status": "unknown"} or (request["op"] == "send" and reply == {"status": "confirmed"}):
                return dict(status="waiting", completed=completed, pending=pending)
            _check(reply is not None)
            history[-1]["reply"] = reply
            _, results = _replay(state)
            _save(path, state)
            completed, pending = len(results), None
        elif completed < len(JOBS):
            pending = _offer(path, call, state, sessions, results)
        return dict(status="done" if completed == len(JOBS) else "waiting", completed=completed, pending=pending)
    except (ValueError, RecursionError):
        return dict(status="blocked", completed=completed, pending=pending)


def groups(path, event):
    sessions = _replay(read_state(path))[0] if path.exists() else []
    members = [dict(handle=handle, label=f"Worker {i + 1}", primary=i == 0)
               for i, handle in enumerate(sessions)]
    return dict(memberTabs=1, groups=[dict(id="main", label="Relay team", members=members)] if members else [])


def view(path, event):
    state = read_state(path) if path.exists() else None
    sessions, results = _replay(state) if state is not None else ([], {})
    history = state["history"] if state is not None else []
    rows = [dict(label="Completed", value=f"{len(results)} of {len(JOBS)}")]
    if event.get("surface") == "tab":
        member = event.get("member")
        if member in sessions:
            count = sum(row["request"].get("session") == member and row["reply"] is not None for row in history)
            rows.append(dict(label=f"Worker {sessions.index(member) + 1}", value=f"Completed {count}"))
    return dict(title=POLICY.capitalize() + " ready", revision=1 + len(history) + len(sessions) + len(results),
                rows=rows, actions=[])
