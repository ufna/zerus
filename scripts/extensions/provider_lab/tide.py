"""Tide checks two independent probes and counts explicit health reports."""

import json
import os
import tempfile
from pathlib import Path


PROBES = (("173 + 98", 271), ("90 - 90", 0))
PROBE_NAMES = ("West", "East")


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
    """Run the offline simulator with its fixed health codes."""
    return _step(path, call, native=False)


def native_step(path, call):
    """Measure arithmetic accuracy with synthetic gauge readings."""
    return _step(path, call, native=True)


def _observe_turns(state, call):
    """Count observed turn starts for confirmed probes since the last snapshot."""
    previous = state.get("turns", {})
    after = previous.get("cursor", 0)
    names = {handle: name for name, handle in state.get("sessions", {}).items()}
    page = call({"op": "events", "after": after})
    # Older hosts can refuse this optional read. Hide old counts.
    turns = {"cursor": after}
    if page.get("gap") is True:
        snapshot = call({"op": "snapshot"})
        if "sessions" in snapshot:
            counts = {names[row["handle"]]: 0 for row in snapshot["sessions"] if row["handle"] in names}
            turns = {"cursor": snapshot["cursor"], "counts": counts}
    elif page.get("gap") is False:
        counts = previous.get("counts", {}).copy()
        for item in page["events"]:
            name = names.get(item["session"])
            if name and after < item["seq"] <= page["cursor"]:
                counts[name] = counts.get(name, 0) + int(item["kind"] == "turn_started")
                after = item["seq"]
        turns = {"cursor": page["cursor"], "counts": counts}
    state["turns"] = turns
    return page.get("gap") is True


def _step(path, call, native):
    """Reconcile one durable request and issue at most one start or send."""
    if path.exists():
        state = json.loads(path.read_bytes())
        if ("answers" in state) != native:
            raise ValueError("Tide needs separate simulator and native checkpoints")
    else:
        reply = call({"op": "targets"})
        targets = reply.get("targets", [])
        state = {"targets": targets, "reports": []}
        if native:
            state["answers"] = []
        if len(targets) != 2 or targets[0] == targets[1]:
            state["reason"] = reply.get("reason", reply.get("status", "invalid-targets"))
        else:
            state["pending"] = _start(state)
            # Subscribe before launching. A gap snapshot leaves too few
            # calls for both a receipt and its possible first submission.
            if native and _observe_turns(state, call):
                _save(path, state)
                return _summary(state)
        _save(path, state)

    if "reason" in state or len(state["reports"]) == 2:
        return _summary(state)

    request = state["pending"]
    reply = call({"op": "receipt", "request": request})
    if reply["status"] == "absent":
        if state.get("issued"):
            state["reason"] = "missing-receipt"
            _save(path, state)
            return _summary(state)
        state["issued"] = True
        _save(path, state)  # A lost return leaves only a receipt check to perform.
        reply = call(request)

    # Read one page when polling a confirmed probe. Only the receipt below
    # can contribute a health report, even if a result event arrives first.
    refreshed = False
    if native and request["op"] == "send":
        previous = state.get("turns")
        _observe_turns(state, call)
        refreshed = previous != state["turns"]
    if reply["status"] in ("unknown", "waiting"):
        # Show the uncertainty without persisting it as a terminal refusal.
        if refreshed:
            _save(path, state)
        return dict(_summary(state), reason=reply["status"])
    if reply["status"] != "confirmed":
        state["reason"] = reply.get("reason", reply["status"])
    elif request["op"] == "start":
        index = len(state["reports"])
        if native:
            state.setdefault("sessions", {})[PROBE_NAMES[index]] = reply["session"]
            text = (f"Tide synthetic gauge {index + 1}. This request only. Compute {PROBES[index][0]}. "
                    "Return the level in cm as one integer. Use mental arithmetic. "
                    "Do not inspect the machine or edit files.")
        else:
            text = "Report machine health. Reply 1 for healthy or 2 for degraded."
        state.pop("issued", None)
        state["pending"] = {
            "op": "send",
            "id": f"probe-{index + 1}",
            "session": reply["session"],
            "text": text,
        }
    elif reply.get("cancelled"):
        state["reason"] = "cancelled"
    elif reply.get("result") is None:
        if refreshed or not state.get("issued"):
            state["issued"] = True
            _save(path, state)
        return _summary(state)
    elif (type(reply["result"]) is not int or not 0 <= reply["result"] <= 0xffffffff
          or (not native and reply["result"] not in (1, 2))):
        state["reason"] = "invalid-result"
    else:
        value = reply["result"]
        if native:
            state["answers"].append(value)
            value = 1 if value == PROBES[len(state["reports"])][1] else 2
        state["reports"].append(value)
        state.pop("issued", None)
        del state["pending"]
        if len(state["reports"]) < 2:
            state["pending"] = _start(state)
    _save(path, state)
    return _summary(state)


API = {"view": 1, "command": 1, "outcome": 1, "groups": 1, "notices": 1, "session.events": 1,
       "input.choices": 1, "input.edit": 1, "input.document": 1}
TITLE_LIMIT = 48
NOTE_BYTES = 256


def groups(path, event):
    state = json.loads(path.read_bytes()) if path.exists() else {}
    sessions = state.get("sessions", {})
    members = [{"handle": sessions[name], "label": name, "primary": False}
               for name in PROBE_NAMES if name in sessions]
    group = {"id": "main", "label": "Tide probes", "members": members}
    result = {"groups": [group] if members else []}
    if "notices/1" in event.get("features", ()):
        result["notices"] = [f"{name} probe is degraded"
                             for name, code in zip(PROBE_NAMES, state.get("reports", [])) if code == 2]
    return result


def _panel(path):
    panel = path.with_suffix(".panel")
    marker = panel.with_suffix(".panel-initialized")
    try:
        state = json.loads(panel.read_bytes())
    except FileNotFoundError:
        if marker.is_file():
            raise ValueError("Missing panel history")
        state = {"selected": 0, "edits": 0, "history": {}}
        _save(panel, state)
    if not marker.is_file():
        marker.touch(exist_ok=False)
    return state


def view(path, event):
    panel = _panel(path)
    state = json.loads(path.read_bytes()) if path.exists() else {}
    reports = state.get("reports", [])
    selected = panel["selected"]
    labels = ["Awaiting report", "Healthy", "Degraded"]
    value = reports[selected] if selected < len(reports) else 0
    native = "answers" in state
    title = panel.get("title", "Synthetic gauges" if native else "Machine health")
    rows = [{"label": "Probe", "value": PROBE_NAMES[selected]},
            {"label": "Status", "value": labels[value]},
            {"label": "Healthy", "value": f"{reports.count(1)} of 2"}]
    turns = state.get("turns", {}).get("counts", {}).get(PROBE_NAMES[selected])
    if native and turns is not None:
        rows.append({"label": "Turns observed", "value": str(turns)})
    actions = [{"id": "next", "label": "Show other probe"}]
    if "input.choices/1" in event.get("features", ()):
        actions.append(dict(id="probe", input="Probe", label="Inspect probe",
                            choices=[dict(value=str(i), label=n) for i, n in enumerate(PROBE_NAMES)]))
    if event["surface"] == "page" and "input.document/1" in event.get("features", ()):
        if "note" in panel:
            rows.append(dict(label="Operator note", value=" ".join(panel["note"].split())))
        actions.append(dict(id="note", label="Import operator note", input="Plain text for this panel only",
                            document=dict(maxBytes=NOTE_BYTES)))
    if event["surface"] == "page" and "input.edit/1" in event.get("features", ()):
        actions.append(dict(id="title", input="Panel title", label="Rename panel",
                            edit=dict(initial=title, max=TITLE_LIMIT)))
    return {
        "title": title if event["surface"] == "page" else "Health check",
        "revision": 1 + 3 * panel["edits"] + len(reports) + int(native),
        "rows": rows,
        "actions": actions,
    }


def command(path, event):
    panel = _panel(path)
    token = event["request"]
    if token in panel["history"]:
        return outcome(path, event)
    if view(path, event)["revision"] != event["revision"]:
        result = "stale"
    elif "document" in event or event["id"] == "note":
        # A note belongs only to the panel. Probes never read it.
        note = event.get("document")
        if (event["id"] == "note" and event["surface"] == "page" and "value" not in event
                and "input.document/1" in event.get("features", ()) and isinstance(note, str)
                and note.strip() and len(note.encode()) <= NOTE_BYTES):
            panel["note"] = note
            panel["edits"] += 1
            result = "applied"
        else:
            result = "refused"
    elif (event["id"] == "title" and event["surface"] == "page" and "input.edit/1" in event.get("features", ())
          and type(event.get("value")) is str and 1 <= len(event["value"]) <= TITLE_LIMIT
          and event["value"].strip() == event["value"] and event["value"].isprintable()):
        panel["title"] = event["value"]
        panel["edits"] += 1
        result = "applied"
    elif (event["id"] == "probe" and event.get("value") in ("0", "1")
          and "input.choices/1" in event.get("features", ())):
        panel["selected"] = int(event["value"])
        panel["edits"] += 1
        result = "applied"
    elif event["id"] != "next" or "value" in event:
        result = "refused"
    else:
        panel["selected"] ^= 1
        panel["edits"] += 1
        result = "applied"
    panel["history"][token] = result
    if len(panel["history"]) > 256:
        del panel["history"][next(iter(panel["history"]))]
    _save(path.with_suffix(".panel"), panel)
    return {"status": result}


def outcome(path, event):
    try:
        history = json.loads(path.with_suffix(".panel").read_bytes())["history"]
    except FileNotFoundError:
        return {"status": "unknown"}
    return {"status": history.get(event["request"], "absent")}
