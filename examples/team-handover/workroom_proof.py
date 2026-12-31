"""Verify one frozen transfer using the operator alone, without loading Workroom.

The trusted caller pins the generation, approved program and native node map.
Workroom's own requests use local task numbers, never Teams identities.
"""

from hashlib import sha256
import json
import re

from proof import _digest, _hex, _require, _uuid


_FIELDS = ("seq", "machine", "request", "id", "op", "digest", "generation",
           "program_digest", "delivery", "wire_digest", "result", "state")


def _assignment(job, positions):
    numbers = ",".join(str(positions[d]) for d in job["deps"])
    return (f"[{numbers}] " if numbers else "") + job["text"]


def validate_case(case):
    _require(type(case) is dict and set(case) == {"nonce", "jobs"} and _uuid(case["nonce"], 4)
             and type(case["jobs"]) is list and 1 <= len(case["jobs"]) <= 16, "Invalid transfer")
    positions, jobs = {}, []
    for number, job in enumerate(case["jobs"], 1):
        _require(type(job) is dict and set(job) == {"node", "deps", "text"}, "Invalid job")
        node, deps, text = job["node"], job["deps"], job["text"]
        _require(type(node) is int and 0 < node < 2**32 and node not in positions
                 and type(deps) is list and len(deps) <= 4
                 and all(type(d) is int and d in positions for d in deps)
                 and deps == sorted(set(deps)), "Invalid dependency order")
        _require(type(text) is str and 0 < len(text) <= 96 and text.strip() == text
                 and text.isprintable() and not text.startswith("[") and len(text.encode()) <= 120
                 and len(_assignment(job, positions)) <= 96, "Invalid assignment")
        positions[node] = number
        jobs.append(dict(job, deps=deps.copy()))
    return dict(case, jobs=jobs)


def _command_digest(event, revision):
    # Views records the complete command event with the default JSON separators.
    return sha256(json.dumps(dict(event, revision=revision), sort_keys=True).encode()).hexdigest()


def _controls(host, generation, case, count, closed):
    jobs = case["jobs"]
    size = len(jobs)
    budget = 3 + 5 * size
    expected = 1 + 2 * (size + 2) + (2 if closed else 0)
    decisions = host.control(limit=expected + 1)
    _require(len(decisions) == expected and all(type(d) is dict for d in decisions),
             "Unexpected installation history")
    install = decisions[0]
    program = install.get("program_digest")
    if any("existing" in dest["slots"][0] for dest in host.targets.values()):
        _require(install.get("project") == case["nonce"] and all(
                 isinstance(dest["slots"][0].get("existing"), dict) for dest in host.targets.values()),
                 "Wrong member transfer")
    scope = _digest(["session.owner/1", list(host.targets.items())])
    _require(_hex(program) and _uuid(install.get("project")) and type(install.get("expires")) is int
             and all(d.get("package") == "example.workroom" and d.get("project") == install["project"]
                     and d.get("generation") == generation and d.get("program_digest") == program
                     and d.get("scope_digest") == scope and d.get("expires") == install["expires"]
                     and type(d.get("seq")) is int and d["seq"] == i and type(d.get("budget")) is int
                     for i, d in enumerate(decisions, 1)), "Changed approval")

    def check(row, action, outcome, remaining):
        _require(row.get("action") == action and row.get("outcome") == outcome
                 and row["budget"] == remaining, "Unexpected decision")

    check(install, "install", "approved", budget)
    if closed:
        check(decisions[-2], "revoke", "confirmed", budget - count)
        check(decisions[-1], "remove", "confirmed", budget - count)
        decisions = decisions[:-2]
    positions = {job["node"]: i for i, job in enumerate(jobs, 1)}
    commands = [dict(id="add", value=_assignment(job, positions)) for job in jobs]
    commands.extend([dict(id="resume"), dict(id="verify")])
    seen = set()
    for i, command in enumerate(commands, 1):
        before, after = decisions[2 * i - 1:2 * i + 1]
        final = command["id"] == "verify"
        remaining = budget - count + size if final else budget
        check(before, "command", "unknown", remaining)
        check(after, "command", "applied", remaining)
        key = before.get("request")
        _require(_hex(key, 32) and key not in seen and after.get("request") == key
                 and _hex(before.get("input_digest")) and after.get("input_digest") is None,
                 "Unverified command")
        seen.add(key)
        event = dict(command, surface="page", selection=None, request=key)
        # Add and resume advance one revision each. The final pass can also
        # follow reservation, submission, delivery and result saves per effect.
        revisions = range(i, i + 4 * (count - size) + 1) if final else (i,)
        _require(any(_command_digest(event, r) == before["input_digest"] for r in revisions),
                 "Wrong command input")
    _require(host.active(generation) == (None if closed else {"digest": program}), "Wrong operator state")
    return program, _digest(decisions)


def _dispatch(jobs, records):
    """Replay only the legal transitions. Independent jobs may interleave."""
    expected = [("work", 1)] * len(jobs)
    accepted, completed, messages = set(), [], []
    for row in records:
        match = re.fullmatch(r"(work|review|verify)-([1-9][0-9]?)-([1-9][0-9]?)", row["id"])
        _require(match and int(match[2]) <= len(jobs), "Unknown assignment")
        kind, n, attempt = match[1], int(match[2]), int(match[3])
        job = jobs[n - 1]
        vote = row["result"]
        _require(type(vote) is int and vote in (0, 1), "Invalid response")
        if kind == "verify":
            _require(len(accepted) == len(jobs) and n == len(completed) + 1
                     and attempt == len(jobs) and vote == 1, "Invalid final check")
            completed.append(dict(node=job["node"], receipt=row["request"]))
        else:
            _require(expected[n - 1] == (kind, attempt) and accepted.issuperset(job["deps"]),
                     "Unexpected or premature dispatch")
            if kind == "work":
                _require(vote == 1, "Worker blocked")
                expected[n - 1] = ("review", attempt)
            elif vote == 1:
                accepted.add(job["node"])
                expected[n - 1] = None
            else:
                _require(attempt == 1, "Correction rejected")
                expected[n - 1] = ("work", 2)

        text = job["text"]
        if kind == "work":
            intro = "Do" if attempt == 1 else "Correct"
            prompt = (f"{intro} task #{n}. “{text}”. Shared folder. Only edit this task's outputs. "
                      "Never delete files. Report 1 done, 0 blocked.")
            messages.append(((n - 1) % 2, prompt))
        else:
            when = " again now" if kind == "verify" else ""
            prompt = (f"Review #{n}{when} read only. “{text}”. Shared folder. Check its current outputs. "
                      "Other files belong here. Report 1 pass, 0 fail.")
            messages.append((2, prompt))
    _require(len(completed) == len(jobs), "Incomplete final checks")
    return messages, completed


def _evidence(host, generation, case, *, closed):
    case = validate_case(case)
    jobs = case["jobs"]
    _require(_uuid(generation, 4) and host.generation == generation
             and len(host.targets) == 3 and all(
                 _hex(t, 32) and type(dest) is dict and _uuid(dest.get("machine"))
                 and type(dest.get("slots")) is list and len(dest["slots"]) == 1
                 for t, dest in host.targets.items()), "Invalid launch scope")
    targets = list(host.targets)
    budget = 3 + 5 * len(jobs)
    rows = host.audit(limit=budget + 1)
    _require(3 + 3 * len(jobs) <= len(rows) <= budget, "Wrong number of effects")
    program, control = _controls(host, generation, case, len(rows), closed)
    requests, wires, records = set(), set(), []
    for seq, row in enumerate(rows, 1):
        _require(type(row) is dict and all(k in row for k in _FIELDS)
                 and type(row["seq"]) is int and row["seq"] == seq
                 and row["generation"] == generation and row["program_digest"] == program
                 and row["state"] == "confirmed" and _uuid(row["request"], 4)
                 and row["request"] not in requests and type(row["id"]) is str and _hex(row["digest"]),
                 "Unverified effect")
        requests.add(row["request"])
        records.append({k: row[k] for k in _FIELDS})

    port = None if closed else host.connect(generation)
    handles = []
    existing = [host.targets[t]["slots"][0].get("existing") for t in targets]
    for i, target in enumerate(targets):
        row = records[i]
        body = dict(op="start", id=f"start-{i + 1}", target=target)
        _require(row["op"] == "start" and row["id"] == body["id"] and row["digest"] == _digest(body)
                 and row["result"] is None and row["delivery"] is None and row["wire_digest"] is None
                 and row["machine"] == host.targets[target]["machine"], "Wrong launch")
        if existing[i]:
            _require(existing[i]["machine_id"] == row["machine"]
                     and existing[i]["name"] == rows[i].get("name"), "Wrong member attachment")
        if not closed:
            reply = port(dict(op="receipt", request=body))
            _require(type(reply) is dict and set(reply) == {"status", "session"}
                     and reply["status"] == "confirmed" and _hex(reply["session"], 32)
                     and reply["session"] not in handles, "Unverified session")
            handles.append(reply["session"])

    sends = records[3:]
    messages, completed = _dispatch(jobs, sends)
    for row, (slot, text) in zip(sends, messages, strict=True):
        _require(row["machine"] == host.targets[targets[slot]]["machine"]
                 and row["op"] == "send" and row["delivery"] == "submitted"
                 and _hex(row["wire_digest"]) and row["wire_digest"] not in wires, "Unverified delivery")
        if existing[slot]:
            _require(rows[row["seq"] - 1].get("name") == existing[slot]["name"], "Wrong member recipient")
        wires.add(row["wire_digest"])
        if not closed:
            body = dict(op="send", id=row["id"], text=text, session=handles[slot])
            _require(row["digest"] == _digest(body), "Wrong request digest")
            reply = port(dict(op="receipt", request=body))
            _require(reply == dict(status="confirmed", result=row["result"]) and type(reply["result"]) is int,
                     "Wrong result receipt")
    if not closed:
        _require(host.active(generation) == {"digest": program}, "Inactive operator")
    return dict(nonce=case["nonce"], generation=generation, program_digest=program, case_digest=_digest(case),
                control_digest=control, completed=completed, records=records)


def verify(host, generation, case):
    """Read each launch and send receipt before revocation, with one controller."""
    return _evidence(host, generation, case, closed=False)


def verify_closed(host, generation, case, evidence):
    """Require the same private audit and command history after verified removal."""
    expected = _evidence(host, generation, case, closed=True)
    _require(evidence == expected and _digest(evidence) == _digest(expected), "Changed Workroom proof")
