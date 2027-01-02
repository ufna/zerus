# zerus-provider: {"id":"example.workshop-agenda","name":"Workshop agenda","api":"provider.session/1","targets":"1","operationLimit":"2","documentBytes":"65536"}
"""Ask for an hour-long workshop and show only a verified, timed agenda."""

from hashlib import sha256
import json
import os
import re


API = {"view": 1}
BRIEF = ("Plan a 60-minute watercolor workshop for beginners. Return 60 and an agenda document "
         "of 4 to 8 lines. Each line must contain the minutes as a positive integer, one tab, "
         "then a short activity. No headings or other text.")


def _agenda(reply):
    text = reply.get("resultDocument")
    if (type(reply.get("result")) is not int or reply["result"] != 60
            or not isinstance(text, str) or not 0 < len(text) <= 65536):
        return []
    rows = []
    total = 0
    lines = text.removesuffix("\n").split("\n")
    if not 4 <= len(lines) <= 8:
        return []
    for line in lines:
        minutes, _, activity = line.removesuffix("\r").partition("\t")
        if (not re.fullmatch("[1-9][0-9]?", minutes) or not 1 <= len(activity) <= 240
                or not activity.isprintable() or activity.strip() != activity):
            return []
        rows.append(dict(label=minutes + " min", value=activity))
        total += int(minutes)
    if total != 60 or sha256(text.encode()).hexdigest() != reply.get("resultDocumentSha256"):
        return []
    return rows


def view(path, event):
    state = json.loads(path.read_bytes()) if path.exists() else {}
    rows = state.get("rows", [dict(label="Status", value="Awaiting agenda")])
    return dict(title="Watercolor workshop", revision=1 + bool(state), rows=rows, actions=[])


def _poll(path, call, request):
    # Reserve once before crossing the port. A missing receipt after a
    # restart never grants another submission.
    marker = path.with_suffix("." + request["op"])
    if marker.exists():
        if json.loads(marker.read_bytes()) != request:
            return {"status": "refused"}
        return call(dict(op="receipt", request=request))
    with marker.open("x", encoding="utf-8") as file:
        json.dump(request, file)
        file.flush()
        os.fsync(file.fileno())
    reply = call(dict(op="receipt", request=request))
    if reply["status"] == "absent":
        call(request)
        return {"status": "unknown"}
    return reply


def native_step(path, call):
    if path.exists():
        return {"status": json.loads(path.read_bytes())["status"], "idle": True}
    targets = call({"op": "targets"}).get("targets", [])
    start = {"status": "refused"}
    if isinstance(targets, list) and len(targets) == 1:
        start = _poll(path, call, dict(op="start", id="start", target=targets[0]))
    if start["status"] == "unknown":
        return {"status": "waiting"}
    rows = []
    if start["status"] == "confirmed" and start.get("session"):
        reply = _poll(path, call, dict(op="send", id="agenda", session=start["session"],
                                       text=BRIEF, resultDocumentBytes=65536))
        if reply["status"] == "unknown" or (reply["status"] == "confirmed" and "result" not in reply):
            return {"status": "waiting"}
        if reply["status"] == "confirmed":
            rows = _agenda(reply)
    status = "done" if rows else "blocked"
    state = dict(status=status, rows=rows or [dict(label="Status", value="No verified agenda")])
    staged = path.with_suffix(".new")
    staged.write_text(json.dumps(state), encoding="utf-8")
    staged.replace(path)
    return {"status": status, "idle": True}
