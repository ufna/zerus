"""Private source archive and reviewed projection for the Teams to Workroom operator."""

from pathlib import Path
import uuid

from bridge import digest, encode, record, require
from proof import _hex, _uuid
from scripts.extensions.provider_lab.session_host import _existing_slots, _scope

PROGRAM = Path(__file__).resolve().parents[1] / "workroom" / "workroom.py"
PACKAGE = "example.workroom"
CHECK = "Check independently. No file or team actions. "


def instructions(case):
    """Translate native predecessors to Workroom positions without parsing task prose."""
    indices = {}
    lines = []
    for job in case["jobs"]:
        deps, text = job["deps"], job["text"]
        require(len(deps) <= 4 and all(node in indices for node in deps),
                "Include every hard prerequisite before its dependent (up to four per task).")
        prefix = "[" + ",".join(str(indices[n]) for n in deps) + "] " if deps else ""
        require(isinstance(text, str) and text and text.isprintable() and text.strip() == text
                and not text.startswith("[") and len(prefix + text) <= 96 and len(text.encode()) <= 120,
                "Expected a short, single-line assignment without dependency markup.")
        lines.append(prefix + text)
        indices[job["node"]] = len(lines)
    return lines


def _index(rows, key):
    result = {row[key]: row for row in rows}
    require(len(result) == len(rows), "Repeated source identity.")
    return result


def selection(snapshot, nodes):
    team = snapshot["team"]
    require(team["status"] == "paused" and team["settings"]["queue"] is True
            and team["settings"]["integration"] == "none"
            and snapshot["team_id"] == team["id"] and _uuid(team["id"])
            and snapshot["project"] == team["project"]
            and type(team["revision"]) is int and 0 < team["revision"] < 2**63 - 2,
            "Pause a queue without automatic branch integration.")
    require(1 <= len(nodes) <= 16 and all(type(n) is int and 0 < n < 2**32 for n in nodes)
            and len(set(nodes)) == len(nodes), "Select 1 to 16 different queue nodes.")
    queue = _index(snapshot["queue"], "id")
    documents = _index(snapshot["tasks"], "uuid")
    pins, jobs = [], []
    for node in nodes:
        row = queue.get(node)
        require(row and row.get("kind", "task") == "task" and row.get("source") == "sent"
                and row.get("state") == "pending" and row.get("admitted") is True
                and row.get("role") and row.get("deps_editable", True) is True
                and not any(row.get(k) for k in ("assignee", "implementer", "hold", "writes",
                                                 "holder", "pending_decision", "provider_policy_stopped")),
                "Select admitted, routed, unassigned To do items with no earlier work.")
        ref = row["task"]
        doc = documents.get(ref["uuid"])
        require(doc and _uuid(ref["uuid"]) and _hex(doc["history_revision"])
                and ref["project"] == doc["project"] == team["project"]
                and doc["team"]["team"] == team["id"] and doc["team"]["home"] == team["home"]
                and doc["writable"] is True and doc["stage"] == "todo" and doc["log"]
                and doc["target"] == {"kind": "any"} and not doc.get("start_confirmed")
                and doc.get("cancelled_at") is None and doc.get("history_next") is None
                and doc.get("log_total", len(doc["log"])) == len(doc["log"])
                and doc.get("history_schema", 1) == 1
                and not any(doc.get(k) for k in ("attachments", "session", "worker", "execution",
                                                  "dispatch_id", "team_invalid", "team_review_link",
                                                  "review_assignment"))
                and not any(entry.get("attachments") for entry in doc["log"]),
                "Missing, incompatible or unrelated task document.")
        deps = [edge["node"] for edge in row.get("deps", [])]
        require(all(edge.get("kind", "hard") == "hard" for edge in row.get("deps", []))
                and all(type(n) is int for n in deps) and deps == sorted(set(deps)),
                "Only distinct hard dependencies are supported.")
        pins.append(dict(node=node, task=ref, history_revision=doc["history_revision"], deps=deps))
        # The approved field is the task body. Never convert comments, old
        # reports, journal entries or previous member identities into prompts.
        jobs.append(dict(node=node, deps=deps, text=doc["text"]))
    require(len({pin["task"]["uuid"] for pin in pins}) == len(nodes), "Repeated source task.")
    return pins, jobs


def check_members(draft):
    """Only an explicitly reviewed roster may use the parked team's conversations."""
    park, review = draft["park"], draft["review"]
    targets = review["targets"]
    if "members" not in draft:
        require(not any("existing" in s for t in targets for s in t["slots"]),
                "Name the three roster members explicitly with --members.")
        return
    snapshot, members = draft["snapshot"], draft["members"]
    team = snapshot["team"]
    roster = _index(snapshot["roster"], "id")
    require(type(members) is list and len(members) == 3
            and all(type(m) is str and m and m in roster for m in members)
            and len(set(members)) == 3 and team.get("lead") in roster and team["lead"] not in members
            and not any(row["state"] == "in_progress" for row in snapshot["queue"]),
            "Select three different non-lead members of a drained, paused team.")
    require(len(targets) == 3 and all(
                t["machine"] == team["home"] and not t.get("alias") and len(t["slots"]) == 1
                and "existing" in t["slots"][0] for t in targets)
            and _existing_slots(targets) and len({t["slots"][0]["existing"]["name"] for t in targets}) == 3,
            "Pin all three existing sessions on the team computer.")
    pins, jobs = selection(snapshot, [item["node"] for item in park["items"]])
    require(park["team"] == team["id"] and review["sha256"] == park["program"]
            and _uuid(park["request_id"], 4) and review["project"] == park["request_id"] == draft["case"]["nonce"]
            and park["expected_revision"] == team["revision"] and encode(pins) == encode(park["items"])
            and draft["case"]["jobs"] == [dict(job, text=CHECK + job["text"]) for job in jobs],
            "The member approval must match this queue transfer, program and read-only assignments.")
    roles = [roster[m]["role"] for m in members]
    queue = _index(snapshot["queue"], "id")
    require(roles[2] == "reviewer" and all(r and r not in ("lead", "reviewer") for r in roles[:2])
            and all(queue[job["node"]]["role"] == roles[i % 2] for i, job in enumerate(jobs)),
            "Match the routed roles in alternating worker order and select a reviewer.")
    folders = set()
    for member, target in zip(members, targets, strict=True):
        seat, slot = roster[member], target["slots"][0]
        session = dict(machine=team["home"], session_id="launch_id:" + slot["existing"]["launch_id"])
        nonce = seat.get("ownership_nonce")
        require(seat.get("session") == session
                and sum(other.get("session") == session for other in roster.values()) == 1
                and seat.get("state") == "active" and seat.get("person_stopped") is False
                and type(seat.get("open_work")) is int and seat["open_work"] == 0
                and type(nonce) is str and 0 < len(nonce.encode()) <= 256
                and seat.get("worktree") == slot["folder"] and seat.get("agent") == slot["agent"]
                and slot.get("account") and seat.get("account") == slot["account"]
                and ("model" not in slot or slot["model"] == seat.get("model")),
                "Expected an available member with the exact launch, account, agent and worktree.")
        folders.add(tuple(slot["expected_directory"]))
    require(len(folders) == 3, "Expected distinct member worktrees.")


def _pin_targets(root, targets, *, shared):
    """Keep local task folders separate from authority records and bind their identities."""
    pinned = []
    folders = {}
    for target in targets:
        slot, = target["slots"]
        if not target.get("alias"):
            path = Path(slot["folder"])
            require(path.is_absolute() and path.resolve(strict=True) == path and path.is_dir()
                    and not root.resolve().is_relative_to(path) and not path.is_relative_to(root.resolve()),
                    "Keep each real working folder and the private transfer directory separate.")
            st = path.stat()
            identity = [st.st_dev, st.st_ino]
            require(slot.get("expected_directory", identity) == identity, "Working folder changed.")
            slot = dict(slot, expected_directory=identity)
        require("expected_directory" in slot, "Review the remote folder's device and inode first.")
        folder = (slot["folder"], slot["expected_directory"])
        require(not shared or folders.setdefault(target["machine"], folder) == folder,
                "Workroom needs one shared folder per computer.")
        pinned.append(dict(target, slots=[slot]))
    return pinned


def prepare(root, source, nodes, targets, *, expires, history=None, members=None):
    """No mutation at either owner. The review digest covers all retained history and slots."""
    require(not source["hold"], "A different transfer is already active.")
    snapshot = source["snapshot"]
    # Reserve room for the native park event and the incremented revision.
    # A full read-only archive is still valid at the ordinary capture limits.
    require(len(snapshot["journal"]) < 512 and len(encode(snapshot)) <= 442 * 1024,
            "Leave room for the reservation in the source history.")
    pins, jobs = selection(snapshot, nodes)
    request = str(uuid.uuid4())
    case = dict(nonce=request, jobs=jobs)
    instructions(case)
    team = snapshot["team_id"]
    project = str(uuid.uuid5(uuid.UUID(team), snapshot["project"]))
    if members is not None:
        # Team worktrees do not share files. Only independent checks of the
        # reviewed assignment itself make sense here, including on final review.
        case["jobs"] = [dict(job, text=CHECK + job["text"]) for job in jobs]
        instructions(case)
        project = request
    require(not any(t.get("alias") and t["machine"] == snapshot["team"]["home"] for t in targets),
            "Use the local path on the team computer.")
    program = digest(PROGRAM.read_bytes())
    park = dict(team=team, request_id=request, expected_revision=snapshot["team"]["revision"],
                items=pins, program=program)
    require(len(targets) == 3 and all(len(t["slots"]) == 1 for t in targets),
            "Approve three one-session targets in worker A, worker B and reviewer order.")
    targets = _pin_targets(root, targets, shared=members is None)
    budget = 3 + 5 * len(nodes)
    review = dict(package=PACKAGE, sha256=program, expires=expires, limit=budget, per_hour=budget,
                  project=project, targets=targets)
    draft = dict(park=park, case=case, snapshot=snapshot, review=review,
                 history=None if history is None else list(history))
    if members is not None:
        draft["members"] = list(members)
    check_members(draft)
    _scope(review)
    root.mkdir(mode=0o700)
    record(root / "draft", draft)
    return digest(encode(draft))


def hold_for(park):
    return dict(transfer=park["request_id"], revision=park["expected_revision"] + 1,
                program=park["program"], items=park["items"])


def check_source(draft, current):
    """Only the native park operation may have changed the reviewed source."""
    before = draft["snapshot"]
    after = current["snapshot"]
    hold = hold_for(draft["park"])
    require(encode(current["hold"]) == encode(hold), "Transfer is not held by this operator.")
    journal = after["journal"]
    require(len(journal) == len(before["journal"]) + 1
            and journal[-1]["request_id"] == hold["transfer"]
            and journal[-1]["kind"] == "park_queue", "Expected exactly one new park entry.")
    expected = dict(before, team=dict(before["team"], revision=hold["revision"]),
                    journal=[*before["journal"], journal[-1]])
    require(encode(after) == encode(expected), "Source changed. Stop and review the original transfer.")
