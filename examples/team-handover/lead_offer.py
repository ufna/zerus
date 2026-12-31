"""Project one native lead's bounded routing choices. No writes or session access."""

import re

from proof import _uuid


def _check(condition):
    if not condition:
        raise ValueError("Invalid lead routing offer")


def _text(value):
    return isinstance(value, str) and value.isprintable() and value.strip() and len(value.encode()) <= 256


def _index(rows, limit):
    _check(type(rows) is list and 1 <= len(rows) <= limit)
    result = {}
    for row in rows:
        key = row["id"]
        _check(isinstance(key, str) and re.fullmatch("[a-z0-9][a-z0-9_-]{0,63}", key)
               and key not in result)
        result[key] = row
    return result


def _members(rows, team, role, batch):
    roster = _index(rows, 201)  # Up to 200 seats plus the lead.
    seen, members, eligible, lead = set(), [], [], None
    for key, row in sorted(roster.items()):
        if "session" not in row:
            continue
        session = row["session"]
        _check(type(session) is dict and set(session) == {"machine", "session_id"}
               and session["machine"] == team["home"])
        ref = session["session_id"]
        _check(isinstance(ref, str) and ref not in seen and (
            ref.startswith("launch_id:") and _uuid(ref.removeprefix("launch_id:"))
            or ref.startswith("run_id:") and _text(ref.removeprefix("run_id:"))))
        seen.add(ref)
        if row.get("state") != "active" or row["person_stopped"] is not False:
            continue
        if key == team["lead"]:
            _check(row["role"] == "lead")
            lead = session.copy()
        elif row["role"] == role:
            if batch:
                _check(type(row["open_work"]) is int and row["open_work"] >= 0)
            member = dict(id=key, session=session.copy())
            eligible.append(member)
            if type(row["open_work"]) is int and row["open_work"] == 0:
                members.append(member)
    _check(lead is not None and (bool(eligible) if batch else len(members) >= 2))
    return lead, members, eligible


def _nodes(rows, project, minimum):
    # Native rank order matters. 'waiting' includes Backlog and unobserved
    # tasks. Only the native service can decide when to hand a task out.
    _check(type(rows) is list and minimum <= len(rows) <= 32)
    seen, tasks, nodes = set(), set(), []
    for row in rows:
        key = row["id"]
        _check(type(key) is int and 0 < key < 2**32 and key not in seen)
        seen.add(key)
        if "task" in row:
            task = row["task"]
            _check(type(task) is dict and set(task) == {"project", "uuid"}
                   and task["project"] == project and _uuid(task["uuid"]) and task["uuid"] not in tasks)
            tasks.add(task["uuid"])
        if (row["kind"] == "task" and row.get("source") == "sent"
                and type(row["phase"]) is int and row["phase"] == 0
                and row["admitted"] is True and row.get("state") == "waiting"
                and type(row["round"]) is int and row["round"] == 1
                and row.get("integrated", False) is False and "decided_by" not in row
                and row.get("hold", False) is False and row["deps_editable"] is True
                and row["holder"] is None and row["assigned_base"] is None
                and row["pending_decision"] is None and row["pending_replaceable"] is False
                and row.get("provider_policy_stopped", False) is False and row["unstaffed"] is None
                and row.get("role", "") == "" and row.get("pipeline", "") == ""
                and row.get("deps", []) == [] and row.get("writes", []) == []
                and "assignee" not in row and "implementer" not in row
                and "stage" not in row and "stage_of" not in row):
            nodes.append(dict(id=key, task=row["task"].copy()))
    _check(len(nodes) >= minimum)
    return nodes


def offer(status, queue, *, batch=False):
    """Read status --bundle and queue --limit 33. The caller must fence the
    revision around both reads and recheck this offer before routing once.
    """
    try:
        _check(status["ok"] is True and queue["ok"] is True and queue["next"] is None
               and status["service_running"] is True)
        team = status["team"]
        _check(_uuid(team["id"]) and _uuid(team["home"]) and _text(team["project"]) and _text(team["owner"])
               and team["status"] == "running" and team["settings"]["queue"] is True
               and team["settings"]["routing"] == "lead" and queue["team"] == team["id"]
               and type(team["revision"]) is int and 0 < team["revision"] < 2**63 - 1
               and "queue_transfer" not in status and "review_transfer" not in status)
        actor = dict(kind="session", person=team["owner"], team=team["id"], member=team["lead"])
        _check(status["actor"] == queue["actor"] == actor)
        bundle = team["bundle"]
        pipeline = bundle["template"]["default_pipeline"]
        role = _index(bundle["pipelines"], 200)[pipeline]["implementer"]
        _check(role != "lead" and role in _index(bundle["roles"], 200))
        lead, members, roster = _members(status["members"], team, role, batch)
        return dict(team=team["id"], project=team["project"], revision=team["revision"],
                    actor=actor, lead=lead, role=role, pipeline=pipeline,
                    nodes=_nodes(queue["rows"], team["project"], 0 if batch else 2),
                    members=members, **(dict(roster=roster) if batch else {}))
    except (KeyError, TypeError) as error:
        raise ValueError("Incomplete lead routing data") from error
