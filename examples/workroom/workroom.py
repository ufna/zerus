# zerus-provider: {"api":"provider.session/1","id":"example.workroom","name":"Workroom","targets":"3"}
"""Workroom, an independent team for short assignments on session/1."""

import hashlib
import json
import re
import sqlite3
import time
from contextlib import closing, contextmanager


API = {"view": 1, "command": 1, "outcome": 1, "groups": 1, "session.activity": 1}
ROLES = ("Worker A", "Worker B", "Reviewer")
PAGE = 8
CHOICES = 4  # Leave four buttons for paging, save and cancel.
MAX_TASKS = 64
MAX_BYTES = 120
RECHECK_BUDGET = 128
HANDLE = re.compile("[0-9a-f]{32}")


def _handle(value):
    return isinstance(value, str) and HANDLE.fullmatch(value) is not None


def _initial():
    return dict(revision=1, running=False, newest=False, page=0, tasks=[], targets=[], crew=[],
                effects=[], returns=0, error="")


def _encode(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True, ensure_ascii=False)


@contextmanager
def _store(path):
    # The marker lets a partial loss fail closed, including on a refresh.
    marker = path.with_name(path.name + ".initialized")
    initialized = marker.exists()
    if initialized and not path.is_file():
        raise ValueError("Missing Workroom state")
    with closing(sqlite3.connect(path, timeout=1)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        schema = db.execute("PRAGMA user_version").fetchone()[0]
        if schema == 0 and not initialized:
            db.execute("CREATE TABLE board (state TEXT NOT NULL)")
            db.execute("INSERT INTO board VALUES (?)", (_encode(_initial()),))
            db.execute("""CREATE TABLE decisions (
                request TEXT PRIMARY KEY, digest BLOB NOT NULL, status TEXT NOT NULL
            ) WITHOUT ROWID""")
            db.execute("PRAGMA user_version=1")
            db.commit()
            marker.touch(exist_ok=True)
            db.execute("BEGIN IMMEDIATE")
        elif schema not in (1, 2, 3) or not initialized:
            raise ValueError("Unrecognized Workroom state")
        db.execute("SELECT request FROM decisions LIMIT 0")
        yield db


def _reader(path):
    return closing(sqlite3.connect(path.absolute().as_uri() + "?mode=ro", uri=True, timeout=1))


def _load(db):
    board = json.loads(db.execute("SELECT state FROM board").fetchone()[0])
    if "links" in board and (db.execute("PRAGMA user_version").fetchone()[0] != 3
                             or not _valid_draft(board)):
        raise ValueError("Invalid dependency draft")
    return board


def _save(db, board, *, advance=True):
    if advance:
        board["revision"] += 1
    db.execute("UPDATE board SET state=?", (_encode(board),))


def _parse(text, number):
    if (not isinstance(text, str) or not text.isprintable()
            or len(text) > 96 or text != text.strip()):
        return None
    needs = []
    if text.startswith("["):
        match = re.fullmatch(r"\[([1-9][0-9]?(?:,[1-9][0-9]?){0,3})\] (.+)", text)
        if not match:
            return None
        needs = [int(n) for n in match[1].split(",")]
        if len(set(needs)) != len(needs) or max(needs) >= number:
            return None
        text = match[2]
    if not text or text != text.strip() or len(text.encode()) > MAX_BYTES:
        return None
    return dict(number=number, text=text, needs=needs, worker=(number - 1) % 2, state="queued",
                round=1)


def _ready(board, task):
    return all(board["tasks"][n - 1]["state"] == "accepted" for n in task["needs"])


def _pending(board):
    return [e for e in board["effects"] if "outcome" not in e]


def _next(board):
    if len(board["crew"]) < len(ROLES):
        role = len(board["crew"])
        if _pending(board):
            return None
        return dict(role=role, request=dict(op="start", id=f"start-{role + 1}",
                                            target=board["targets"][role]))
    busy = {e["role"] for e in _pending(board)}
    for stage in ("review", "returned", "queued"):
        candidates = board["tasks"]
        if stage == "queued" and board["newest"]:
            candidates = reversed(candidates)
        for task in candidates:
            final = stage == "review" and board.get("check_size") == len(board["tasks"])
            if task["state"] != stage or not (final or _ready(board, task)):
                continue
            review = stage == "review"
            role = 2 if review else task["worker"]
            if role in busy:
                continue
            n = task["number"]
            text = task["text"]
            if review:
                when = " again now" if final else ""
                prompt = (f"Review #{n}{when} read only. “{text}”. Shared folder. Check its current outputs. "
                          "Other files belong here. Report 1 pass, 0 fail.")
                key = "verify" if final else "review"
            else:
                intro = "Correct" if stage == "returned" else "Do"
                prompt = (f"{intro} task #{n}. “{text}”. Shared folder. Only edit this task's outputs. "
                          "Never delete files. Report 1 done, 0 blocked.")
                key = "work"
            attempt = board["check_size"] if final else task["round"]
            request = dict(op="send", id=f"{key}-{n}-{attempt}",
                           session=board["crew"][role], text=prompt)
            return dict(role=role, task=n, request=request, final=final)
    return None


def _activity(sample):
    if (type(sample) is dict and set(sample) == {"state", "since", "sampled"}
            and type(sample["state"]) is str and type(sample["since"]) is int and type(sample["sampled"]) is int
            and 0 < sample["since"] <= sample["sampled"] <= time.time() <= sample["sampled"] + 120):
        return {"working": "working", "idle": "idle", "needs_attention": "needs attention",
                "exited": "exited", "unreadable": "activity unavailable"}.get(sample["state"])


def _settle(board, effect, reply, samples):
    request = effect["request"]
    status = reply["status"]
    if status in ("unknown", "absent"):
        # A missing receipt after reservation might mean the caller died
        # before admission. Only a later reply to this exact request can help.
        effect["missing"] = status == "absent"
        return
    effect.pop("missing", None)
    if status == "refused":
        effect["outcome"] = "refused"
        board["error"] = "Operator refused " + request["id"]
        if "task" in effect:
            board["tasks"][effect["task"] - 1].update(state="blocked", reason="Operator refused")
        return
    if status != "confirmed":
        raise ValueError("Unexpected session receipt")
    role = effect["role"]
    if request["op"] == "start":
        handle = reply.get("session")
        if not _handle(handle) or handle in board["crew"] or role != len(board["crew"]):
            board["error"] = "Expected a distinct confirmed session"
            effect["outcome"] = "invalid"
            return
        board["crew"].append(handle)
        effect["outcome"] = handle
        return
    if "result" not in reply:
        effect["delivered"] = True
        if request["op"] == "send" and _activity(reply.get("activity")):
            samples[request["id"]] = reply["activity"]
        return
    vote = reply["result"]
    task = board["tasks"][effect["task"] - 1]
    if type(vote) is not int or vote not in (0, 1):
        effect["outcome"] = "invalid"
        task.update(state="blocked", reason="Unexpected result")
        return
    effect["outcome"] = vote
    if effect.get("final"):
        # A previous acceptance is historical. A failed check must never
        # give a worker another opportunity to write to the shared folder.
        if vote and _ready(board, task):
            task.update(state="accepted", verified=True)
        elif vote:
            task.update(state="blocked", reason="Prerequisite failed final check")
        else:
            task.update(state="blocked", reason="Final check failed")
    elif role != 2:
        if vote:
            task["state"] = "review"
        else:
            task.update(state="blocked", reason="Worker blocked")
    elif vote:
        task["state"] = "accepted"
    elif task["round"] == 1:
        board["returns"] += 1
        task.update(state="returned", round=2)
    else:
        task.update(state="blocked", reason="Second review declined")


def _reason(board):
    if board["error"]:
        return board["error"]
    for effect in _pending(board):
        if effect.get("missing"):
            return "Missing receipt for " + effect["request"]["id"]
    return ""


def _summary(board):
    tasks = board["tasks"]
    done = sum(t["state"] == "accepted" for t in tasks)
    pending = [e["request"]["id"] for e in _pending(board)]
    if _reason(board):
        status = "blocked"
    elif tasks and done == len(tasks):
        status = "done"
    elif not board["running"]:
        status = "paused"
    elif not pending and len(board["crew"]) == 3 and not _next(board):
        status = "blocked"
    else:
        status = "active"
    return dict(status=status, revision=board["revision"], completed=done, total=len(tasks),
                returns=board["returns"], pending=pending, idle=status != "active" and not pending)


def native_step(path, call):
    """Poll up to three receipts. Reserve one new action only when two calls remain."""
    with _store(path) as db:
        board = _load(db)
        # Rebuild a bounded set only from the sends still awaiting results.
        # Sampling alone must not advance the board revision.
        previous = board.pop("activity", {})
        samples = {}
        before = _encode(board)
        available = 4
        for effect in _pending(board):
            reply = call(dict(op="receipt", request=effect["request"].copy()))
            available -= 1
            _settle(board, effect, reply, samples)
        if board["running"] and not _reason(board) and available >= 2:
            if not board["targets"]:
                targets = call({"op": "targets"}).get("targets")
                if (type(targets) is not list or len(targets) != 3
                        or not all(map(_handle, targets)) or len(set(targets)) != 3):
                    board["error"] = "Approve three distinct targets"
                    _save(db, board)
                    return _summary(board)
                board["targets"] = targets.copy()
            effect = _next(board)
            if effect:
                board["effects"].append(effect)
                if "task" in effect:
                    task = board["tasks"][effect["task"] - 1]
                    task["state"] = "checking" if effect["role"] == 2 else "working"
                # Consume the one opportunity to submit *before* querying the
                # operator. Reopening this checkpoint can only poll the receipt.
                _save(db, board)
                db.commit()
                db.execute("BEGIN IMMEDIATE")
                if _load(db) != board:
                    raise ValueError("Workroom changed during admission")
                request = effect["request"]
                reply = call(dict(op="receipt", request=request.copy()))
                if reply["status"] == "absent":
                    reply = call(request.copy())
                _settle(board, effect, reply, samples)
        changed = _encode(board) != before
        if samples:
            board["activity"] = samples
        if changed or previous != samples:
            _save(db, board, advance=changed)
        return _summary(board)


def _bound(board):
    # The first result also establishes provisional Codex conversations.
    return {e["role"] for e in board["effects"]
            if e["request"]["op"] == "send" and type(e.get("outcome")) is int}


def groups(path, event):
    if not path.is_file():
        return {"groups": []}
    with _reader(path) as db:
        board = _load(db)
    bound = _bound(board)
    members = [dict(handle=handle, label=ROLES[i], primary=False)
               for i, handle in enumerate(board["crew"]) if i in bound]
    if not members:
        return {"groups": []}
    return dict(groups=[dict(id="team", label="Workroom", members=members)], memberTabs=1)


def _editable(board):
    return [t for t in board["tasks"] if t["number"] > 1 and t["state"] == "queued"]


def _valid_draft(board):
    draft = board["links"]
    if not isinstance(draft, dict) or board["running"] or _pending(board) or _reason(board):
        return False
    choices = _editable(board)
    count = len(choices)
    if set(draft) != {"page"}:
        if set(draft) != {"page", "task", "needs"}:
            return False
        n, needs = draft["task"], draft["needs"]
        if (type(n) is not int or n not in [t["number"] for t in choices]
                or type(needs) is not list or len(needs) > 4
                or not all(type(d) is int and 1 <= d < n for d in needs)
                or len(needs) != len(set(needs))):
            return False
        count = n - 1
    return type(draft["page"]) is int and 0 <= draft["page"] * CHOICES < count


def _links_view(board):
    """Keep the saved graph fixed until one explicit, revision-checked save."""
    draft = board["links"]
    tasks, number = board["tasks"], draft.get("task")
    rows, actions = [], []
    result = dict(revision=board["revision"], title="Workroom", rows=rows, actions=actions)
    if number is None:
        choices = _editable(board)
        rows.append(dict(label="Edit dependencies", value="Choose a queued task. Assignments stay paused."))
    else:
        task = tasks[number - 1]
        choices = tasks[:number - 1]
        needs = draft["needs"]
        rows.append(dict(label=f"Task #{number}", value=task["text"]))
        for label, links in (("Saved", task["needs"]), ("Preview", needs)):
            rows.append(dict(label=label, value=", ".join(f"#{n}" for n in links) or "No prerequisites"))
        # Show all direct prerequisites, even across pages. Include other
        # links among these nodes so the preview preserves their ordering.
        result["graph"] = [
            dict(id=f"task-{n}", label=f"#{n}  {_label(board, tasks[n - 1])}",
                 after=[f"task-{d}" for d in tasks[n - 1]["needs"] if d in needs])
            for n in needs
        ] + [dict(id=f"task-{number}", label=f"#{number}  Preview", after=[f"task-{n}" for n in needs])]
        if len(needs) == 4:
            rows.append(dict(label="Four prerequisites", value="Remove one before adding another."))
    start = draft["page"] * CHOICES
    if len(choices) > CHOICES:
        rows.append(dict(label="Choices", value=f"{start + 1} to {min(start + CHOICES, len(choices))} of {len(choices)}"))
    for candidate in choices[start:start + CHOICES]:
        n = candidate["number"]
        rows.append(dict(label=f"#{n}  {_label(board, candidate)}", value=candidate["text"]))
        if number is None:
            actions.append(dict(id=f"choose-{n}", label=f"Edit #{n}"))
        elif n in needs:
            actions.append(dict(id=f"drop-{n}", label=f"Remove #{n}"))
        elif len(needs) < 4 and candidate["state"] != "blocked":
            actions.append(dict(id=f"require-{n}", label=f"Require #{n}"))
    if start:
        actions.append(dict(id="links-prev", label="Earlier tasks"))
    if start + CHOICES < len(choices):
        actions.append(dict(id="links-next", label="Later tasks"))
    if number is not None and set(needs) != set(task["needs"]):
        actions.append(dict(id="save-links", label="Save dependencies"))
    actions.append(dict(id="cancel-links", label="Cancel"))
    return result


def _change_links(board, key):
    draft = board["links"]
    # Accept only buttons shown for this page, revision and current draft.
    if not any(a["id"] == key for a in _links_view(board)["actions"]):
        return "refused"
    if key in ("links-prev", "links-next"):
        draft["page"] += 1 if key == "links-next" else -1
    elif key in ("cancel-links", "save-links"):
        if key == "save-links":
            n = draft["task"]
            board["tasks"][n - 1]["needs"] = draft["needs"]
            board["page"] = (n - 1) // PAGE
        del board["links"]
    else:
        action, item = key.split("-")
        n = int(item)
        if action == "choose":
            draft.update(task=n, needs=board["tasks"][n - 1]["needs"].copy(), page=(n - 2) // CHOICES)
        elif action == "drop":
            draft["needs"].remove(n)
        else:
            draft["needs"] = sorted([*draft["needs"], n])
    return "applied"


def _actions(board):
    actions = []
    if not _reason(board):
        size = len(board["tasks"])
        verification = board.get("check_size") == size
        checking = verification and any(t["state"] in ("review", "checking") for t in board["tasks"])
        if size < MAX_TASKS and not checking:
            actions.append(dict(id="add", label="Add task", input="Task or [1,2] dependent task"))
        if (not verification and _summary(board)["status"] == "done"
                and len(board["effects"]) + size <= RECHECK_BUDGET):
            actions.append(dict(id="verify", label=f"Recheck all outputs ({size} messages)"))
        if any(t["state"] == "queued" for t in board["tasks"]):
            actions.append(dict(id="edit", label="Edit queued task",
                                input="Task number and replacement, e.g. 3 [1,2] Check files"))
        if not board["running"] and not _pending(board) and _editable(board):
            actions.append(dict(id="dependencies", label="Edit dependencies"))
        if not checking:
            first = "oldest" if board["newest"] else "newest"
            actions.append(dict(id="order", label=f"Choose {first} ready task first"))
    if board["tasks"] and _summary(board)["status"] != "done":
        if board["running"]:
            actions.append(dict(id="pause", label="Pause new assignments"))
        elif not _reason(board):
            actions.append(dict(id="resume", label="Start or resume"))
    if board["page"]:
        actions.append(dict(id="prev", label="Previous tasks"))
    if (board["page"] + 1) * PAGE < len(board["tasks"]):
        actions.append(dict(id="next", label="Next tasks"))
    return actions


def _member(board, event):
    member = event.get("member")
    if (event.get("surface") != "tab" or not _handle(event.get("selection"))
            or member not in board["crew"]):
        return None, [], {}
    role = board["crew"].index(member)
    if role not in _bound(board):
        return None, [], {}
    assigned = [t for t in board["tasks"] if t["worker"] == role or role == 2]
    ranks = {"working": 0, "checking": 0, "returned": 1, "review": 1,
             "queued": 2, "blocked": 3, "accepted": 4}
    tasks = sorted(assigned, key=lambda t: (ranks[t["state"]], t["number"]))[:PAGE]
    offers = {}
    if role < 2 and not _reason(board) and "links" not in board:
        for t in tasks:
            if t["state"] == "queued":
                offers[f"move-{role}-{t['number']}.{event['selection']}"] = t
    return role, tasks, offers


def _label(board, task):
    for effect in _pending(board):
        if effect.get("task") == task["number"] and not effect.get("delivered"):
            return "Waiting for delivery receipt"
    if task["state"] == "queued":
        return "Ready" if _ready(board, task) else "Waiting"
    if task["state"] == "blocked":
        return task["reason"]
    if board.get("check_size") == len(board["tasks"]):
        if task["state"] == "review":
            return "Waiting for final check"
        if task.get("verified"):
            return "Rechecked"
    return {
        "working": "Correcting" if task["round"] == 2 else "Working",
        "review": "Ready for review",
        "checking": "In review",
        "returned": "Returned",
        "accepted": "Accepted after correction" if task["round"] == 2 else "Accepted",
    }[task["state"]]


def view(path, event):
    with _store(path) as db:
        board = _load(db)
    page = event.get("surface") == "page" and event.get("selection") is None and "member" not in event
    if page and "links" in board:
        return _links_view(board)
    summary = _summary(board)
    rows = [dict(label=summary["status"].title(),
                 value=f"{summary['completed']} of {summary['total']} accepted, {summary['returns']} returned")]
    result = dict(revision=board["revision"], title="Workroom", rows=rows, actions=[])
    if _reason(board):
        rows.append(dict(label="Needs attention", value=_reason(board)))
    if page:
        result["actions"] = _actions(board)
        rows.append(dict(label="Ready tasks", value="Newest first" if board["newest"] else "Oldest first"))
        if (summary["status"] == "done" and board.get("check_size") != summary["total"]
                and len(board["effects"]) + summary["total"] > RECHECK_BUDGET):
            rows.append(dict(label="Final check", value="Not enough operations left to recheck every output."))
        start = board["page"] * PAGE
        tasks = board["tasks"][start:start + PAGE]
        if not tasks:
            rows.append(dict(label="Get started", value="Add a task up to 120 UTF-8 bytes. Start the team when ready."))
        elif summary["status"] == "paused":
            rows.append(dict(label="Paused", value="New assignments wait. Existing work can finish."))
    else:
        role, tasks, offers = _member(board, event)
        if role is None:
            rows.append(dict(label="Team", value="Open a Workroom member from the Sessions list."))
            return result
        result["title"] += " / " + ROLES[role]
        for key, task in offers.items():
            result["actions"].append(dict(id=key, label=f"Give #{task['number']} to {ROLES[1 - role]}"))
    visible = {t["number"] for t in tasks}
    hints = {}
    samples = board.get("activity")
    for effect in _pending(board):
        request = effect["request"]
        if type(samples) is dict and request["op"] == "send" and effect.get("delivered"):
            hint = _activity(samples.get(request["id"]))
            if hint:
                agent = "Reviewer" if effect["role"] == 2 else "Session"
                hints[effect["task"]] = f"  /  {agent} {hint}"
    graph = []
    for task in tasks:
        n = task["number"]
        label = f"#{n}  {ROLES[task['worker']]}  {_label(board, task)}" + hints.get(n, "")
        prefix = ("After " + ", ".join(f"#{d}" for d in task["needs"]) + "  ") if task["needs"] else ""
        rows.append(dict(label=label, value=prefix + task["text"]))
        graph.append(dict(id=f"task-{n}", label=f"#{n}  {_label(board, task)}",
                          after=[f"task-{d}" for d in task["needs"] if d in visible]))
    if graph:
        result["graph"] = graph
    return result


def _change(board, event):
    if type(event.get("revision")) is not int or event["revision"] != board["revision"]:
        return "stale"
    key = event.get("id")
    if "member" in event:
        role, _, offers = _member(board, event)
        if not isinstance(key, str) or key not in offers or "value" in event:
            return "refused"
        offers[key]["worker"] = 1 - role
        return "applied"
    if (event.get("surface") != "page" or event.get("selection") is not None
            or "selection" not in event):
        return "refused"
    if "links" in board:
        return "refused" if "value" in event else _change_links(board, key)
    action = next((a for a in _actions(board) if a["id"] == key), None)
    if not action or ("input" in action) != ("value" in event):
        return "refused"
    tasks = board["tasks"]
    if key == "add":
        task = _parse(event["value"], len(tasks) + 1)
        if not task:
            return "refused"
        if _summary(board)["status"] in ("done", "blocked"):
            board["running"] = False
        tasks.append(task)
        board["page"] = (len(tasks) - 1) // PAGE
    elif key == "verify":
        # No worker can be running or queued when this offer is issued.
        # Each batch size has exactly one set of distinct reviewer tickets.
        board.update(check_size=len(tasks), running=True)
        for task in tasks:
            task.update(state="review", verified=False)
    elif key == "edit":
        value = event["value"]
        match = isinstance(value, str) and re.fullmatch(r"([1-9][0-9]?) (.+)", value)
        if not match or len(value) > 96 or int(match[1]) > len(tasks):
            return "refused"
        number = int(match[1])
        task = _parse(match[2], number)
        if not task or tasks[number - 1]["state"] != "queued":
            return "refused"
        task["worker"] = tasks[number - 1]["worker"]
        tasks[number - 1] = task
    elif key == "dependencies":
        choices = _editable(board)
        index = sum(t["number"] <= board["page"] * PAGE for t in choices)
        board["links"] = dict(page=min(index, len(choices) - 1) // CHOICES)
    elif key == "order":
        board["newest"] = not board["newest"]
    elif key in ("prev", "next"):
        board["page"] += 1 if key == "next" else -1
    elif key in ("pause", "resume"):
        board["running"] = key == "resume"
    return "applied"


def command(path, event):
    request = event["request"]
    if not _handle(request):
        return {"status": "refused"}
    digest = hashlib.sha256(_encode(event).encode()).digest()
    with _store(path) as db:
        row = db.execute("SELECT digest,status FROM decisions WHERE request=?", (request,)).fetchone()
        if row:
            return {"status": row[1] if digest == row[0] else "refused"}
        # Bounded without eviction. A missing row can still prove absence.
        if db.execute("SELECT count(*) FROM decisions").fetchone()[0] >= 16384:
            return {"status": "refused"}
        board = _load(db)
        status = _change(board, event)
        if status == "applied":
            # Fence older writers before they can ignore an active editor
            # or interpret a failed final check as a request for correction.
            if event["id"] == "dependencies":
                db.execute("PRAGMA user_version=3")
            elif event["id"] == "verify" and db.execute("PRAGMA user_version").fetchone()[0] == 1:
                db.execute("PRAGMA user_version=2")
            _save(db, board)
        db.execute("INSERT INTO decisions VALUES (?,?,?)", (request, digest, status))
        return {"status": status}


def outcome(path, event):
    if not path.is_file():
        return {"status": "unknown"}
    try:
        with _reader(path) as db:
            row = db.execute("SELECT status FROM decisions WHERE request=?", (event["request"],)).fetchone()
    except sqlite3.Error:
        return {"status": "unknown"}
    return {"status": row[0] if row else "absent"}
