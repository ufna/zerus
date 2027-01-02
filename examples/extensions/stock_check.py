# zerus-provider: {"id":"example.stock-check","name":"Stock check","api":"provider.session/1","targets":"1","operationLimit":"2","documentBytes":"65536"}
"""Send one tab-separated stock list to an agent and compare its count locally."""

import json
import os
import re


API = {"view": 1, "command": 1, "outcome": 1, "input.document": 1}
ROW = re.compile(r"[A-Z0-9-]{1,24}\t([0-9]{1,6})\t([0-9]{1,6})")


def _save(path, state):
    staged = path.with_suffix(".new")
    with staged.open("w", encoding="utf-8") as file:
        json.dump(state, file)
        file.flush()
        os.fsync(file.fileno())
    staged.replace(path)


def view(path, event):
    state = json.loads(path.read_bytes()) if path.exists() else {}
    rows = [dict(label="Status", value=state.get("status", "Choose a stock list on the provider page"))]
    actions = []
    if not state and event["surface"] == "page" and "input.document/1" in event.get("features", ()):
        rows.append(dict(label="Format", value="No header. Use 1–24 uppercase letters, digits or hyphens for the SKU "
                         "and 1–6 digits for each number."))
        actions.append(dict(id="check", label="Send stock list to agent", document=dict(maxBytes=65536),
                            input="Separate uppercase SKU, quantity and reorder level with tabs. One item per line."))
    if "answer" in state:
        rows.extend([dict(label="Below reorder level", value=str(state["expected"])),
                     dict(label="Agent count", value=str(state["answer"]))])
    revision = 1 if not state else 2 if state["status"] == "Checking" else 3
    return dict(title="Stock check", revision=revision, rows=rows, actions=actions)


def command(path, event):
    if path.exists():
        return {"status": "stale"}  # The outcome callback resolves a lost confirmation.
    text = event.get("document")
    if (event["id"] != "check" or event["revision"] != 1 or "value" in event or not view(path, event)["actions"]
            or not isinstance(text, str) or not text.isascii() or not 0 < len(text) <= 65536):
        return {"status": "refused"}
    expected = 0
    for line in text.removesuffix("\n").split("\n"):
        match = ROW.fullmatch(line.removesuffix("\r"))
        if not match:
            return {"status": "refused"}
        expected += int(match[1]) < int(match[2])
    _save(path, dict(command=event["request"], document=text, expected=expected, status="Checking"))
    return {"status": "applied"}


def outcome(path, event):
    applied = path.exists() and json.loads(path.read_bytes())["command"] == event["request"]
    return {"status": "applied" if applied else "absent"}


def native_step(path, call):
    if not path.exists():
        return {"status": "draft", "idle": True}
    state = json.loads(path.read_bytes())
    if state["status"] != "Checking":
        return {"status": state["status"], "idle": True}
    first = "pending" not in state
    if first:
        if "session" in state:
            state["pending"] = dict(op="send", id="count", session=state["session"], document=state.pop("document"),
                                    text="Each stock row has SKU, quantity and reorder level. Return the number "
                                         "of rows where quantity is strictly below reorder level.")
        else:
            targets = call({"op": "targets"}).get("targets", [])
            if not isinstance(targets, list) or len(targets) != 1:
                state["status"] = "Blocked"
                _save(path, state)
                return {"status": "Blocked", "idle": True}
            state["pending"] = dict(op="start", id="start", target=targets[0])
        _save(path, state)  # On restart, only the original receipt is eligible.
    request = state["pending"]
    reply = call({"op": "receipt", "request": request})
    if first and reply["status"] == "absent":
        reply = call(request)
    if reply["status"] == "unknown" or (
            request["op"] == "send" and reply["status"] == "confirmed" and "result" not in reply):
        return {"status": state["status"]}
    del state["pending"]
    state["status"] = "Blocked"
    if reply["status"] == "confirmed" and request["op"] == "start" and reply.get("session"):
        state["session"] = reply["session"]
        state["status"] = "Checking"
    elif (reply["status"] == "confirmed" and request["op"] == "send"
          and type(reply["result"]) is int and 0 <= reply["result"] <= 0xffffffff):
        state["answer"] = reply["result"]
        state["status"] = "Counts agree" if reply["result"] == state["expected"] else "Check discrepancy"
    _save(path, state)
    return {"status": state["status"], "idle": state["status"] != "Checking"}
