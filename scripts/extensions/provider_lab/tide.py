"""Tide polls two simulated machines and counts explicit health reports."""

import json
import os
import tempfile
from pathlib import Path


def _save(path, state):
    with tempfile.TemporaryDirectory(dir=path.parent) as scratch:
        staged = Path(scratch) / "tide"
        with staged.open("wb") as tmp:
            tmp.write(json.dumps(state).encode())
            tmp.flush()
            os.fsync(tmp.fileno())
        staged.replace(path)


def _start(state):
    index = len(state["reports"])
    return {"op": "start", "id": f"start-{index + 1}", "target": state["targets"][index]}


def _summary(state):
    reports = state["reports"]
    counts = {"completed": len(reports), "healthy": reports.count(1)}
    if "reason" in state:
        return {"status": "blocked", "reason": state["reason"], **counts}
    return {"status": "done" if len(reports) == 2 else "running", **counts}


def step(path, call):
    """Reconcile one durable request and issue at most one start or send."""
    if path.exists():
        state = json.loads(path.read_bytes())
    else:
        reply = call({"op": "targets"})
        targets = reply.get("targets", [])
        state = {"targets": targets, "reports": []}
        if len(targets) != 2 or targets[0] == targets[1]:
            state["reason"] = reply.get("reason", reply.get("status", "invalid-targets"))
        else:
            state["pending"] = _start(state)
        _save(path, state)

    if "reason" in state or len(state["reports"]) == 2:
        return _summary(state)

    request = state["pending"]
    reply = call({"op": "receipt", "id": request["id"]})
    if reply["status"] == "absent":
        reply = call(request)

    if reply["status"] != "confirmed":
        state["reason"] = reply.get("reason", reply["status"])
    elif request["op"] == "start":
        state["pending"] = {
            "op": "send",
            "id": f"probe-{len(state['reports']) + 1}",
            "session": reply["session"],
            "text": "Report machine health. Reply 1 for healthy or 2 for degraded.",
        }
    elif reply.get("cancelled"):
        state["reason"] = "cancelled"
    elif "result" not in reply:
        return _summary(state)
    elif type(reply["result"]) is not int or reply["result"] not in (1, 2):
        state["reason"] = "invalid-result"
    else:
        state["reports"].append(reply["result"])
        del state["pending"]
        if len(state["reports"]) < 2:
            state["pending"] = _start(state)
    _save(path, state)
    return _summary(state)
