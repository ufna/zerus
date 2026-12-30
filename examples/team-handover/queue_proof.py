"""Verify a bounded queue using the installed session operator's receipts."""

from graphlib import TopologicalSorter

from proof import _digest, _hex, _require, _uuid


_FIELDS = ("seq", "machine", "request", "id", "op", "digest", "generation",
           "program_digest", "delivery", "wire_digest", "result", "state")


def validate_case(case):
    """Check the whole graph, including work that stays with the original owner."""
    _require(type(case) is dict and set(case) == {"nonce", "jobs", "limit"}
             and _uuid(case["nonce"], 4) and type(case["jobs"]) is list
             and 1 <= len(case["jobs"]) <= 16 and type(case["limit"]) is int
             and 1 <= case["limit"] <= len(case["jobs"]), "Invalid queue")
    graph = {}
    jobs = []
    for job in case["jobs"]:
        _require(type(job) is dict and set(job) == {"node", "add", "deps"}
                 and type(job["node"]) is int and 0 < job["node"] < 2**32 and job["node"] not in graph
                 and type(job["add"]) is int and 1 <= job["add"] <= 9999
                 and type(job["deps"]) is list and len(job["deps"]) < len(case["jobs"])
                 and all(type(n) is int and 0 < n < 2**32 for n in job["deps"])
                 and len(set(job["deps"])) == len(job["deps"]), "Invalid job")
        graph[job["node"]] = job["deps"].copy()
        jobs.append(dict(job, deps=graph[job["node"]]))
    _require(all(n in graph for deps in graph.values() for n in deps), "Unknown dependency")
    TopologicalSorter(graph).prepare()  # CycleError is a ValueError.
    return dict(case, jobs=jobs)


def _approval(host, generation, budget, closed):
    decisions = host.control(limit=4)
    history = [("install", "approved", budget)]
    if closed:
        history.extend([("revoke", "confirmed", 0), ("remove", "confirmed", 0)])
    _require(_uuid(generation, 4) and host.generation == generation
             and all(type(d) is dict and type(d.get("budget")) is int for d in decisions)
             and [(d.get("action"), d.get("outcome"), d.get("budget")) for d in decisions] == history,
             "Unexpected installation history")
    install = decisions[0]
    program = install.get("program_digest")
    scope = _digest(["session.owner/1", list(host.targets.items())])
    _require(_hex(program) and _uuid(install.get("project")) and type(install.get("expires")) is int
             and all(d.get("package") == "example.queue" and d.get("project") == install["project"]
                     and d.get("generation") == generation and d.get("program_digest") == program
                     and d.get("scope_digest") == scope and d.get("expires") == install.get("expires")
                     for d in decisions), "Changed approval")
    _require(host.active(generation) == (None if closed else {"digest": program}), "Wrong operator state")
    return program


def _receipt(port, row, **body):
    _require(row["digest"] == _digest(body), "Wrong request digest")
    reply = port(dict(op="receipt", request=body))
    _require(type(reply) is dict and reply.get("status") == "confirmed", "Missing receipt")
    return reply


def _evidence(host, generation, case, *, closed):
    case = validate_case(case)
    _require(1 <= len(host.targets) <= 2 and all(
        _hex(t, 32) and type(dest) is dict and _uuid(dest.get("machine"))
        and type(dest.get("slots")) is list and len(dest["slots"]) == 1
        for t, dest in host.targets.items()), "Invalid target scope")
    targets = list(host.targets)
    limit = case["limit"]
    budget = limit + min(limit, len(targets))
    program = _approval(host, generation, budget, closed)
    rows = host.audit(limit=budget + 1)
    _require(len(rows) == budget, "Unexpected number of effects")
    records = []
    requests = set()
    for seq, row in enumerate(rows, 1):
        _require(type(row) is dict and all(k in row for k in _FIELDS)
                 and type(row["seq"]) is int and row["seq"] == seq
                 and row["state"] == "confirmed" and row["generation"] == generation
                 and row["program_digest"] == program and _uuid(row["request"], 4)
                 and row["request"] not in requests and _hex(row["id"]) and _hex(row["digest"]),
                 "Unverified effect")
        requests.add(row["request"])
        records.append({k: row[k] for k in _FIELDS})

    # Derive dispatch order from the audit. Two nodes may ask identical questions.
    pending = {_digest(["send", case, job["node"]]): job for job in case["jobs"]}
    results = {}
    sessions = []
    wires = set()
    effects = iter(records)
    port = None if closed else host.connect(generation)
    for index in range(limit):
        slot = index % len(targets)
        target = targets[slot]
        machine = host.targets[target]["machine"]
        if index < len(targets):
            start = next(effects)
            body = dict(op="start", id=_digest(["start", case, slot]), target=target)
            _require(start["op"] == "start" and start["machine"] == machine and start["id"] == body["id"]
                     and start["digest"] == _digest(body) and start["result"] is None
                     and start["wire_digest"] is None and start["delivery"] is None, "Wrong launch")
            if not closed:
                reply = _receipt(port, start, **body)
                _require(set(reply) == {"status", "session"} and _hex(reply["session"], 32)
                         and reply["session"] not in sessions, "Unverified session")
                sessions.append(reply["session"])

        send = next(effects)
        job = pending.pop(send["id"], None)
        _require(job and all(n in results for n in job["deps"]), "Unexpected or premature dispatch")
        left = sum(results[n] for n in job["deps"])
        result = send["result"]
        _require(send["op"] == "send" and send["machine"] == machine and send["delivery"] == "submitted"
                 and _hex(send["wire_digest"]) and send["wire_digest"] not in wires
                 and type(result) is int and 0 <= result < 2**32 and result == left + job["add"],
                 "Unverified job result")
        if not closed:
            answer = _receipt(port, send, op="send", id=send["id"], session=sessions[slot],
                              text=f"Add {left} and {job['add']}")
            _require(set(answer) == {"status", "result"} and type(answer["result"]) is int
                     and answer["result"] == result, "Wrong result receipt")
        wires.add(send["wire_digest"])
        results[job["node"]] = result

    if not closed:
        _require(host.active(generation) == {"digest": program}, "Inactive operator")
    return dict(nonce=case["nonce"], generation=generation, program_digest=program, case_digest=_digest(case),
                completed=[dict(node=n, result=r) for n, r in results.items()],
                remaining=[j["node"] for j in pending.values()], records=records)


def verify(host, generation, case):
    """Check exact bodies against the live receipt port before removing the program."""
    return _evidence(host, generation, case, closed=False)


def verify_closed(host, generation, case, evidence):
    """After removal compare the retained audit to the original receipt-verified proof."""
    expected = _evidence(host, generation, case, closed=True)
    # JSON distinguishes integers from booleans and floating-point values.
    _require(evidence == expected and _digest(evidence) == _digest(expected), "Changed queue proof")
