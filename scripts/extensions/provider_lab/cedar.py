"""Cedar schedules a simulated import in 30 sequential, reviewed batches."""

import json
import sqlite3
from contextlib import closing


def _request(state):
    sessions = state["sessions"]
    if len(sessions) < 4:
        # Lead and first implementer on one computer, second and reviewer on the other.
        return {
            "op": "start",
            "id": f"start-{len(sessions) + 1}",
            "target": state["targets"][len(sessions) // 2],
        }

    lead, first, second, reviewer = sessions
    batch = state["completed"] + 1
    attempt = state["attempt"]
    phase = state["phase"]
    if phase == "prepare":
        session = lead
        text = f"Check checkpoint {batch - 1} and confirm 100 fixture rows for batch {batch}."
    elif phase == "import":
        session = first if batch % 2 else second
        text = (
            f"Import batch {batch} from checkpoint {batch - 1}, attempt {attempt}. "
            "Stage 100 fixture rows and verify unique keys."
        )
        if attempt > 1:
            text += " Correct the returned batch before resubmitting."
    else:
        session = reviewer
        text = (
            f"Review batch {batch}, attempt {attempt} for gaps and duplicates. "
            f"Approve checkpoint {batch} with 1 or return for corrections with 2."
        )
    return {"op": "send", "id": f"{phase}-{batch}-{attempt}", "session": session, "text": text}


def _accept(state, reply):
    if reply["status"] != "confirmed":
        state["blocked"] = reply.get("reason", reply["status"])
        return
    if state["pending"]["op"] == "start":
        state["sessions"].append(reply["session"])
    elif reply.get("cancelled"):
        state["blocked"] = "cancelled"
        return
    elif "result" not in reply:
        return
    elif type(reply["result"]) is not int:
        state["blocked"] = "invalid-result"
        return
    elif reply["result"] == 2 and state["phase"] == "review":
        state["returned"] += 1
        state["attempt"] += 1
        state["phase"] = "import"
    elif reply["result"] != 1:
        state["blocked"] = "unexpected-result"
        return
    elif state["phase"] == "review":
        state["completed"] += 1
        state["attempt"] = 1
        state["phase"] = "prepare"
    else:
        state["phase"] = "import" if state["phase"] == "prepare" else "review"
    del state["pending"]


def _save(db, state):
    with db:
        db.execute("INSERT OR REPLACE INTO scheduler VALUES (1, ?)", (json.dumps(state),))


def step(path, call):
    """Run one serialized tick, keeping the exact request across process exits."""
    with closing(sqlite3.connect(path)) as db:
        db.execute("CREATE TABLE IF NOT EXISTS scheduler (id INTEGER PRIMARY KEY, data TEXT)")
        row = db.execute("SELECT data FROM scheduler WHERE id = 1").fetchone()
        if row:
            state = json.loads(row[0])
        else:
            state = dict(completed=0, returned=0, attempt=1, phase="prepare", sessions=[])
            reply = call({"op": "targets"})
            if "targets" in reply:
                state["targets"] = reply["targets"]
            else:
                state["blocked"] = reply.get("reason", reply["status"])
                _save(db, state)

        targets = state.get("targets")
        if "blocked" not in state and (
            not isinstance(targets, list)
            or len(targets) != 2
            or not all(isinstance(t, str) and t for t in targets)
            or targets[0] == targets[1]
        ):
            state["blocked"] = "two-distinct-targets-required"
            _save(db, state)

        if "blocked" not in state and state["completed"] < 30:
            if "pending" in state:
                reply = call({"op": "receipt", "id": state["pending"]["id"]})
                if reply["status"] == "absent":
                    reply = call(state["pending"])
            else:
                state["pending"] = _request(state)
                _save(db, state)
                reply = call(state["pending"])
            _accept(state, reply)
            if "pending" not in state or "blocked" in state:
                _save(db, state)

    report = dict(completed=state["completed"], returned=state["returned"])
    if "blocked" in state:
        return dict(report, status="blocked", reason=state["blocked"])
    return dict(report, status="done" if state["completed"] == 30 else "running")
