# zerus-provider: {"id":"example.focus-queue","name":"Focus queue","api":"provider.view/1"}
"""A private, ordered list shared between the page and the session tab.

Open this file in the Extensions manager. It needs no server, accounts or
session permissions. The desktop treats action labels and items as plain text.
"""

import json
import os

API = {"view": 1, "command": 1, "outcome": 1}
LIMIT = 8


def load(path):
    if not path.exists():
        return {"revision": 1, "items": [], "completed": 0, "receipts": {}}
    return json.loads(path.read_text(encoding="utf-8"))


def screen(state):
    items = state["items"]
    rows = [{"label": "Completed", "value": str(state["completed"])}]
    if items:
        rows.extend({"label": "Now" if n == 1 else f"Up next {n - 1}", "value": item}
                    for n, item in enumerate(items, start=1))
    else:
        rows.append({"label": "Now", "value": "Add something to focus on."})
    actions = []
    if len(items) < LIMIT:
        actions.append({"id": "add", "label": "Add", "input": "What needs your attention?"})
    if items:
        actions.append({"id": "finish", "label": "Mark first item done"})
    if len(items) > 1:
        actions.append({"id": "defer", "label": "Move first item to the end"})
    return {"title": "Focus queue", "revision": state["revision"], "rows": rows, "actions": actions}


def view(path, event):
    return screen(load(path))


def command(path, event):
    state = load(path)
    receipts = state["receipts"]
    request = event["request"]
    if request in receipts:
        return {"status": receipts[request]}
    action = event["id"]
    if (event["revision"] != state["revision"]
            or action not in {item["id"] for item in screen(state)["actions"]}):
        return {"status": "stale"}
    items = state["items"]
    if action == "add":
        items.append(event["value"])
    elif action == "finish":
        items.pop(0)
        state["completed"] += 1
    elif action == "defer":
        items.append(items.pop(0))
    state["revision"] += 1
    receipts[request] = "applied"
    if len(receipts) > 256:
        del receipts[next(iter(receipts))]
    # A single checkpoint publishes the edit and its receipt together.
    pending = path.with_suffix(".new")
    pending.write_text(json.dumps(state), encoding="utf-8")
    os.replace(pending, path)
    return {"status": "applied"}


def outcome(path, event):
    # The host allows at most one unresolved command. The newest receipt
    # cannot be evicted until that command is resolved.
    return {"status": load(path)["receipts"].get(event["request"], "absent")}
