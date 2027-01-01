"""Read a redacted page of WhiteWh runner admissions under the caller's operator lease."""

import json
import sqlite3

if __package__:
    from . import runner
else:
    import runner


LIMIT = 64
EVENTS = ("passed", "failed", "timeout", "crashed", "output_limit", "wrong_output",
          "invalid_artifact", "wrong_artifact")


def _check(ok):
    if not ok:
        raise ValueError("Invalid measurement journal")


def _integer(value, low=0, high=2**53 - 1):
    _check(type(value) is int and low <= value <= high)
    return value


def _bounded(db, ticket):
    # Check sizes before asking the runner to decode a record. Its verifier
    # can also follow one direct, independently measured cache origin.
    runner.validate_ticket(ticket)
    row = db.execute("""SELECT CASE WHEN typeof(r.scope)='blob' AND length(r.scope) BETWEEN 1 AND 65536
        AND length(r.request)=32 AND length(r.approved)=64 AND length(r.cache_key)=64
        AND (p.ticket IS NULL OR (typeof(p.receipt)='blob' AND length(p.receipt) BETWEEN 1 AND 32768
                                  AND length(p.payload)<=128)) THEN r.scope END
        FROM whitewh_runs AS r LEFT JOIN whitewh_receipts AS p ON r.ticket=p.ticket
        WHERE r.ticket=?""", (ticket,)).fetchone()
    _check(row and row[0])
    scope = json.loads(row[0], object_pairs_hook=runner._unique)
    _check(type(scope) is dict)
    return scope


def _event(event):
    state, code = event["state"], event.get("exit")
    _check(state in EVENTS)
    if state == "timeout":
        _check(code is None)
    else:
        _integer(code, -127, 255)
        if state == "failed":
            _check(code > 0)
        elif state not in ("crashed", "output_limit"):
            _check(code == 0)
    return dict(state=state, durationMs=_integer(event["durationMs"]), exit=code)


def _step(budget, outcome, fallback):
    name = budget["name"]
    _check(runner._id(name))
    retries = _integer(budget.get("retries", 0), 0, 2)
    step = dict(name=name, seconds=_integer(budget["seconds"], 1, 300),
                memoryMiB=_integer(budget["memoryMiB"], 64, 2048), retries=retries,
                state=fallback, durationMs=None, attempts=[])
    if outcome is None:
        return step
    _check(outcome["name"] == name)
    state = step["state"] = outcome["state"]
    if state != "reused":
        _check(state in EVENTS or state == "flaky")
        events = outcome.get("attempts", [outcome])
        _check(type(events) is list and 1 <= len(events) <= retries + 1)
        step.update(durationMs=_integer(outcome["durationMs"]), attempts=[_event(e) for e in events])
    return step


def _item(db, ticket):
    scope = _bounded(db, ticket)
    origin = scope.get("reuse") or scope.get("buildReuse")
    if origin:
        _bounded(db, origin["ticket"])
    references = scope.get("objectReuse", [])
    _check(type(references) is list and len(references) <= 8)
    if references:
        for ticket_id in {ref["ticket"] for ref in references if ref is not None}:
            _bounded(db, ticket_id)
    result = runner._read_result(db, ticket)
    scope, receipt = result["scope"], result.get("receipt")
    generation, budgets = scope["generation"], scope["steps"]
    _check(runner.source.session_host._id(generation) and type(scope["full"]) is bool
           and type(scope.get("recheck", False)) is bool and type(budgets) is list and 2 <= len(budgets) <= 9
           and budgets[0]["name"] == "build" and len({s["name"] for s in budgets}) == len(budgets))
    _check(all(ticket not in s["name"] and result["request"] not in s["name"] for s in budgets))
    mode = ("worker" if "offload" in scope else "verdict_reuse" if scope["reuse"]
            else "build_reuse" if scope.get("buildReuse") else "local")
    item = dict(generation=generation, task=_integer(scope["task"], 1, LIMIT),
                attempt=_integer(scope["attempt"], 1, 10), full=scope["full"], recheck=scope.get("recheck", False),
                admissionSha256=runner._digest(["whitewh.measurement/1", generation, result["scopeSha256"],
                                                result["request"]]),
                status=result["status"], verdict=None, mode=mode, measuredAt=None, resourceWaitMs=None)
    recorded, fallback = [], "unconfirmed"
    if references:
        item["objectCount"] = len(references)
        if receipt and receipt.get("objects"):
            item["reusedObjects"] = (sum(receipt["ccacheHits"]) if "ccacheHits" in receipt else
                                     sum(ref is not None for ref in references))
    if receipt is not None:
        item.update(verdict=receipt["verdict"], measuredAt=_integer(receipt["measuredAt"], 1, 253402300799))
        timing = receipt.get("offload", receipt)
        if "resourceWaitMs" in timing:
            item["resourceWaitMs"] = _integer(timing["resourceWaitMs"])
        recorded = receipt["steps"]
        _check(type(recorded) is list and len(recorded) <= len(budgets))
        fallback = "reused" if mode == "verdict_reuse" else "not_run"
        _check(bool(recorded) == (mode != "verdict_reuse"))
        for i, outcome in enumerate(recorded):
            reused = i == 0 and mode == "build_reuse"
            if item["verdict"] == "fail" and i == len(recorded) - 1:
                _check(not reused and outcome["state"] not in ("passed", "reused"))
            else:
                _check(outcome["state"] == ("reused" if reused else "passed"))
    item["steps"] = [_step(budget, recorded[i] if i < len(recorded) else None, fallback)
                     for i, budget in enumerate(budgets)]
    return item


def inspect(host):
    """Newest admissions across this installation, including prior generations.

    The caller holds host._lock. Neither a measurement nor an applied
    notification proves that the task was accepted. An admission without
    a receipt describes only the approved plan, even when it selected reuse.
    """
    host._current()
    db = host.db
    if not all(runner._exists(db, name) for name in ("whitewh_runs", "whitewh_receipts")):
        return dict(items=[], truncated=False)
    try:
        rows = db.execute("""SELECT CASE WHEN length(ticket)=32 THEN ticket END FROM whitewh_runs
                             ORDER BY rowid DESC LIMIT ?""", (LIMIT + 1,)).fetchall()
        return dict(items=[_item(db, row[0]) for row in rows[:LIMIT]], truncated=len(rows) > LIMIT)
    except (runner.ReviewError, sqlite3.Error, KeyError, ValueError, TypeError, IndexError, RecursionError):
        raise ValueError("Invalid measurement journal") from None
