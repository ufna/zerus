"""Private, read-only capture through the public Teams and Tasks CLI."""

from collections import Counter
from hashlib import sha256
import json
import os
import selectors
import subprocess
import time

from proof import _digest, _hex, _require, _uuid


_SNAPSHOT = 450 * 1024
_PAGES = {"queue": (16, 32), "journal": (128, 512)}
_LOG_PAGE = 80
_STATES = ("waiting", "pending", "in_progress", "reported", "accepted", "cancelled")


def _size(value):
    size = len(json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode())
    _require(size <= _SNAPSHOT, "Source snapshot exceeds 450 KiB")
    return size


def _object(pairs):
    obj = dict(pairs)
    _require(len(obj) == len(pairs), "Duplicate CLI field")
    return obj


def _read(cli, *args):
    # Bound even the first response, before decoding a potentially large page.
    deadline = time.monotonic() + 15
    operation = " ".join(args[:2])
    data = bytearray()
    with subprocess.Popen([cli, *args, "--json"], stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as child:
        try:
            with selectors.DefaultSelector() as poll:
                poll.register(child.stdout, selectors.EVENT_READ)
                while True:
                    _require(poll.select(deadline - time.monotonic()), "Source read timed out")
                    block = os.read(child.stdout.fileno(), 65536)
                    if not block:
                        break
                    data.extend(block)
                    _require(len(data) <= 1024 * 1024, "Oversized source page")
            _require(child.wait(timeout=deadline - time.monotonic()) == 0, f"Could not read {operation}")
        finally:
            if child.poll() is None:
                child.kill()
    return json.loads(data.decode(), object_pairs_hook=_object)


def _hold(status, team_id):
    team = status["team"]
    _require(status["ok"] is True and team["id"] == team_id
             and type(team["revision"]) is int and team["revision"] > 0
             and team["status"] in ("running", "paused", "stopped", "archived")
             and status.get("review_transfer") is None, "Incompatible team")
    hold = status.get("queue_transfer")
    if hold is not None:
        _require(team["status"] == "paused" and _uuid(hold["transfer"]) and _hex(hold["program"])
                 and type(hold["revision"]) is int and hold["revision"] == team["revision"]
                 and type(hold["items"]) is list and 1 <= len(hold["items"]) <= 16,
                 "Invalid queue transfer")
    return hold


def current_hold(cli, team_id):
    """Look up a reservation for discard, including when a task is unreadable."""
    _require(_uuid(team_id), "Expected a team UUID")
    try:
        return _hold(_read(cli, "team", "status", "--team", team_id), team_id)
    except (AttributeError, KeyError, TypeError, OSError, subprocess.SubprocessError) as error:
        raise ValueError("Unreadable or incompatible status") from error


def _status(cli, team_id):
    status = _read(cli, "team", "status", "--team", team_id, "--bundle")
    hold = _hold(status, team_id)
    team, members, counts = status["team"], status["members"], status["counts"]
    project = team["project"]
    _require(_uuid(team["home"]) and type(team["bundle"]) is dict and team["bundle"]
             and isinstance(project, str) and project.strip() and project.isprintable()
             and not project.startswith("-") and len(project.encode()) <= 256
             and not status.get("archive_cleanup_pending"), "Incompatible team")
    _require(type(members) is list and type(counts["members"]["total"]) is int
             and 1 <= len(members) == counts["members"]["total"] <= 201
             and all(isinstance(m["id"], str) and m["id"] for m in members), "Incomplete team roster")
    ids = {m["id"] for m in members}
    _require(len(ids) == len(members) and team["lead"] in ids, "Invalid roster identities")
    # Exclude service liveness, health and timers. Retain the complete bundle,
    # roster and queue reservation while comparing the two source reads.
    return team, members, counts["nodes"], hold


def _rows(cli, team_id, command, *, recovery=False):
    limit, maximum = _PAGES[command]
    if recovery:
        # A committed handback can be the first event on the next page.
        maximum += limit
    rows, seen, flags = [], set(), []
    while True:
        page = _read(cli, "team", command, "--team", team_id, "--limit", str(limit), *flags)
        batch, cursor = page["rows"], page["next"]
        _require(page["ok"] is True and page["team"] == team_id and type(batch) is list
                 and len(batch) <= limit and len(rows) + len(batch) <= maximum
                 and (cursor is None) == (len(batch) < limit),
                 "Incomplete or excessive team page")
        rows.extend(batch)
        _size(rows)
        if cursor is None:
            return rows
        # A full final page can be followed by an empty page.
        _require(isinstance(cursor, str) and cursor.startswith("t1.")
                 and cursor.isprintable() and len(cursor) <= 4096 and cursor not in seen,
                 "Invalid team cursor")
        seen.add(cursor)
        flags = ["--after", cursor]


def reclaimed(cli, team_id, request_id):
    """Resolve competing native decisions. The original owner must still confirm the body."""
    events = _rows(cli, team_id, "journal", recovery=True)
    return any(row["request_id"] == request_id and row["kind"] == "reclaim_queue" for row in events)


def _intake(team_id, journal):
    admitted, requests, previous = {}, set(), 0
    for row in journal:
        seq, refs, request = row["seq"], row["refs"], row["request_id"]
        _require(type(seq) is int and seq > previous and type(row["at_ms"]) is int
                 and isinstance(request, str) and request and request not in requests
                 and isinstance(row["kind"], str) and row["kind"] and type(row["actor"]) is dict
                 and isinstance(row["text"], str) and type(refs) is list
                 and all(isinstance(ref, str) for ref in refs), "Invalid team journal")
        previous = seq
        requests.add(request)
        # Only native operation references bind a task after silent key cleanup.
        if row["kind"] in ("add_task", "add_reviewed_task"):
            teams = [r for r in refs if r.startswith("team:")]
            tasks = [r[5:] for r in refs if r.startswith("task:")]
            _require(teams == ["team:" + team_id] and len(tasks) == 1 and _uuid(tasks[0]),
                     "Ambiguous task intake")
            admitted[tasks[0]] = None
    return admitted


def _task(cli, team, key, archived, admitted):
    project = team["project"]
    prefix = sha256(f"{project}\n{key}".encode()).hexdigest() + ":"
    args = ("task", "get", key, "--project", project, "--history-limit", str(_LOG_PAGE),
            "--attachments", "metadata")
    flags, log, seen, header = [], [], set(), None
    while True:
        page = _read(cli, *args, *flags)
        task = page["task"].copy()
        batch, cursor = task.pop("log"), task.pop("history_next")
        total = task["log_total"]
        _require(page["project"]["id"] == project == task["project"] and task["uuid"] == key
                 and type(task["history_schema"]) is int and task["history_schema"] == 1
                 and _hex(task["history_revision"]) and type(total) is int and 1 <= total <= 320
                 and type(batch) is list and 0 < len(batch) == min(_LOG_PAGE, total - len(log)),
                 "Incompatible task history")
        _require(header is None or _digest(task) == _digest(header), "Task changed during capture")
        header = task
        for entry in batch:
            identity = entry["id"]
            _require(isinstance(identity, str) and identity.startswith(prefix)
                     and 0 < len(identity[len(prefix):].encode()) <= 256 and identity.isprintable()
                     and identity not in seen and type(entry["at"]) is int
                     and isinstance(entry["kind"], str) and entry["kind"], "Invalid history entry")
            seen.add(identity)
        # Pages arrive newest first. Keep native order within each page,
        # including equal timestamps. No field in a log becomes an instruction.
        log[:0] = batch
        _size(log)
        if cursor is None:
            break
        _require(len(log) < total and cursor == batch[0]["id"], "Invalid history cursor")
        flags = ["--history-before", cursor]
    _require(len(log) == total and log[0]["kind"] == "created"
             and all(a["at"] <= b["at"] and b["kind"] != "created" for a, b in zip(log, log[1:])),
             "Incomplete or unordered task history")
    marker = task.get("team")
    released = archived or team["status"] in ("stopped", "archived")
    _require(task.get("team_invalid", False) is False and (not archived or task["stage"] == "done")
             and (marker == dict(team=team["id"], home=team["home"])
                  or (marker is None and released and key in admitted)), "Unrelated or unfinished task")
    return dict(task, log=log, history_next=None)


def _check_hold(hold, queue, tasks):
    if hold is None:
        return
    nodes = {r["id"]: r for r in queue}
    revisions = {t["uuid"]: t["history_revision"] for t in tasks}
    seen = set()
    for item in hold["items"]:
        node = item["node"]
        _require(type(node) is int and node not in seen and nodes[node]["task"] == item["task"]
                 and revisions[item["task"]["uuid"]] == item["history_revision"]
                 and _digest([d["node"] for d in nodes[node].get("deps", [])]) == _digest(item["deps"]),
                 "Queue transfer no longer matches source")
        seen.add(node)


def capture(cli, team_id, *, history=()):
    """Capture live tasks and named Done documents. This grants no authority.

    Pass history=None for every additional task in the native intake journal.
    The team revision brackets the reads. Independent task edits still need
    the native per-document revision checks at park and a fresh comparison.
    """
    _require(_uuid(team_id) and (history is None or (
             isinstance(history, (tuple, list)) and len(history) <= 32
             and all(_uuid(k) for k in history) and len(set(history)) == len(history))),
             "Expected a team and distinct historical task UUIDs")
    try:
        status = _status(cli, team_id)
        team, roster, counts, hold = status
        queue = _rows(cli, team_id, "queue")
        journal = _rows(cli, team_id, "journal")
        admitted = _intake(team_id, journal)
        states = Counter(row["state"] for row in queue)
        _require(journal and set(states) <= set(_STATES)
                 and all(type(counts[s]) is int and counts[s] == states[s] for s in _STATES)
                 and all(type(r["id"]) is int and 0 < r["id"] < 2**32 for r in queue)
                 and len({r["id"] for r in queue}) == len(queue), "Incomplete team queue")
        keys = []
        for row in queue:
            ref = row["task"]
            _require(set(ref) == {"project", "uuid"} and ref["project"] == team["project"]
                     and _uuid(ref["uuid"]) and ref["uuid"] not in keys, "Duplicate or unrelated queue task")
            keys.append(ref["uuid"])
        if history is None:
            history = [k for k in admitted if k not in keys]
        _require(len(history) <= 32 and set(history).isdisjoint(keys), "Excessive or duplicate history")
        snapshot = dict(team_id=team_id, project=team["project"], team=team,
                        roster=roster, queue=queue, journal=journal, tasks=[])
        used = _size(snapshot)
        for key in [*keys, *history]:
            task = _task(cli, team, key, key in history, admitted)
            used += _size(task) + bool(snapshot["tasks"])  # one comma after the first task
            _require(used <= _SNAPSHOT, "Source snapshot exceeds 450 KiB")
            snapshot["tasks"].append(task)
        _check_hold(hold, queue, snapshot["tasks"])
        _require(_digest(status) == _digest(_status(cli, team_id)), "Team changed during capture")
        return dict(hold=hold, snapshot=snapshot)
    except (AttributeError, KeyError, TypeError, OSError, subprocess.SubprocessError) as error:
        raise ValueError("Unreadable or incompatible source") from error
