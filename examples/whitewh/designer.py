"""Export a WhiteWh plan to an offline graph and review draft edits.

The only commands this companion can issue are page navigation and edits to
unreleased tasks. SessionViews checks the active generation and ticket on
every request. No owner CLI is ever needed.
"""

import argparse
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import uuid

if __package__:
    from .configure import recognized, checkpoint_team, operation_limit, DEFAULT_OPERATIONS
    from .whitewh import pipeline_stages, stage_limit
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from configure import recognized, checkpoint_team, operation_limit, DEFAULT_OPERATIONS
    from whitewh import pipeline_stages, stage_limit
    sys.path.pop(0)

HERE = Path(__file__).resolve().parent
PROGRAM = HERE / "whitewh.py"
PAGE = dict(provider="whitewh.teams", surface="page", selection=None)
FORMAT = "whitewh.draft/1"
LIMIT = 64
ACTIONS = {"workflow", "profile", "phases", "select", "open", "history", "home", "next", "prev",
           "add", "edit", "links", "save", "settings", "minutes", "task"}


class Refused(ValueError):
    pass


def check(ok, reason="Unexpected WhiteWh projection"):
    if not ok:
        raise Refused(reason)


def match(pattern, value):
    found = re.fullmatch(pattern, value)
    check(found)
    return found.groups()


def fields(rows):
    return {r["label"]: r["value"] for r in rows}


def canonical(value):
    return json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":"), allow_nan=False)


class Pages:
    """One writer. Stop at any intervening revision, stale offer or lost result."""

    def __init__(self, request, *, title_bytes=108, operations=DEFAULT_OPERATIONS):
        self.request = request
        self.operations = operations
        self.title_bytes = title_bytes
        self.read()

    def read(self, revision=None):
        reply = self.request(dict(PAGE, op="view"))
        check("unresolved" not in reply, "Resolve the outstanding command in the operator first")
        self.token, self.view = reply["token"], reply["view"]
        self.revision = self.view["revision"]
        self.offered = {a["id"] for a in self.view["actions"]}
        check(revision is None or revision == self.revision, "Concurrent change. Inspect the plan")
        return self.view

    def click(self, action, value=None):
        check(action in ACTIONS or re.fullmatch(r"(?:need|drop)-[1-9][0-9]?", action))
        check(action in self.offered, "Action unavailable. Inspect the plan")
        binding = dict(PAGE, token=self.token)
        command = dict(binding, op="command", id=action)
        if value is not None:
            command["value"] = str(value)
        result = self.request(command)
        if result == {"status": "unknown"}:
            result = self.request(dict(binding, op="outcome"))
        check(result == {"status": "applied"}, "Unconfirmed command. Check the operator before continuing")
        return self.read(self.revision + 1)

    def home_phase(self):
        check(self.view["title"].endswith(" / Plan"), "Return to Plan before using Designer")
        label, = (r["label"] for r in self.view["rows"] if r["label"].startswith("Phase "))
        return int(match(r"Phase ([1-8])  (?:Draft|Released)", label)[0])

    def select(self, phase):
        self.click("phases")
        self.click("select", phase)
        check(self.home_phase() == phase)

    def card(self, number, roles):
        view = self.click("open", number)
        row, *details = view["rows"]
        data = fields(details)
        state, = match(fr"#{number}  (.+)", row["label"])
        minutes, attempt, rounds, lock = match(
            r"(\d+) minutes(?:  /  Work (?:\d+s finished|pending|timing incomplete))?"
            r"  /  Attempt (\d+)  /  Automatic limit (\d+)(?:  /  Output lock (.*))?", data["Plan"])
        node = view["graph"][-1]
        check(node["id"] == f"t{number}")
        deps = [int(match(r"t(\d+)", n)[0]) for n in node["after"]]
        check(data.get("Depends on") == (", ".join(f"#{n}" for n in deps) or "None"))
        route = re.sub(r"^Sub-team (?:lead|for #[1-9][0-9]?)  /  ", "", data["Assignment"])
        owners = [role for role in roles if route == "Work / " + role or
                  route.startswith("Work / " + role + "  →  ")]
        check(len(owners) == 1, "Ambiguous role labels. Rename them in Designer")
        history = []
        budget, capacity = 0, 108
        if "history" in self.offered:
            self.click("history")
            for _ in range(10):  # At most ten attempts of six stages each.
                history.extend(self.view["rows"][2:])
                if "next" not in self.offered:
                    break
                self.click("next")
            else:
                raise Refused("History exceeds the provider limit")
        else:
            check("edit" in self.offered and state == "Draft")
            used, _, limit, *_ = data["Message budget"].split()
            budget = int(used) - len(row["value"].encode())
            capacity = int(limit)
            check(0 <= budget <= capacity <= 384)
        self.click("home")
        return dict(id=number, phase=self.home_phase(), title=row["value"], state=state,
                    deps=deps, minutes=int(minutes), attempt=int(attempt), rounds=int(rounds),
                    lock=lock or "", pipeline=data["Pipeline"].split("  /  ")[0], owner=owners[0],
                    route=data["Assignment"], acceptance=data["Acceptance"], reserved=budget,
                    capacity=capacity, details=data.get("Details", "") + data.get("Details (part 2)", ""),
                    issue=data.get("Findings") or data.get("Routing", ""), history=history)

    def snapshot(self, identity):
        selected = self.home_phase()
        first = self.view["rows"][0]
        accepted, total, returns, effects = map(int, match(
            rf"(\d+) of (\d+) accepted, (\d+) returned, (\d+) of {self.operations} operations reserved", first["value"]))
        check(total <= LIMIT and effects <= self.operations)
        goal = fields(self.view["rows"]).get("Goal", "")
        team = self.view["title"].removesuffix(" / Plan")
        self.click("workflow")
        profile = self.click("profile")["rows"]
        while "next" in self.offered:
            check(len(profile) <= 11)
            more = self.click("next")["rows"]
            check(more[:3] == profile[:3])
            profile = profile + more[3:]
        roles = [row["label"] for row in profile[3:]]
        check(3 <= len(roles) <= 16 and len(set(roles)) == len(roles))
        self.click("home")
        phases = []
        for i, row in enumerate(self.click("phases")["rows"][1:], 1):
            status, mode = match(fr"(?:Selected  )?{i}  (Draft|Complete|Released)  (Barrier|Parallel)", row["label"])
            phases.append(dict(name=row["value"].rsplit("  /  ", 1)[0], state=status, barrier=mode == "Barrier"))
        self.click("select", selected)
        tasks = [self.card(n, roles) for n in range(1, total + 1)]
        if self.home_phase() != selected:
            self.select(selected)
        check(sum(t["state"] == "Accepted" for t in tasks) == accepted)
        return dict(**identity, revision=self.revision, team=team, goal=goal, state=first["label"],
                    titleBytes=self.title_bytes,
                    returns=returns, effects=effects, roles=profile[3:], phases=phases, tasks=tasks)

    def edit_links(self, before, after):
        # The provider offers four candidates per page. Free slots before adding
        # new links. Only Save changes the real graph.
        check("edit" in self.offered, "Expected a draft")
        self.click("links")
        remove = set(before) - set(after)
        add = set(after) - set(before)
        preview = [n for n in before if n not in remove] + sorted(add)
        for action, todo in (("drop", remove), ("need", add)):
            if not todo:
                continue
            for _ in range(16):
                if "prev" not in self.offered:
                    break
                self.click("prev")
            for _ in range(16):
                for n in sorted(todo):
                    key = f"{action}-{n}"
                    if key in self.offered:
                        self.click(key)
                        todo.remove(n)
                if not todo:
                    break
                self.click("next")
            check(not todo)
        check(fields(self.view["rows"])["Preview"] == (", ".join(f"#{n}" for n in preview) or "None"))
        self.click("save")
        check(self.view["graph"][-1]["after"] == [f"t{n}" for n in after])


def identity(host, digest):
    active = host.active(host.generation)
    check(active and active["digest"] == digest and not host.unsettled(), "Inactive or mismatched installation")
    install, = host.control(limit=1)
    check(install["action"] == "install" and install["package"] == PAGE["provider"])
    return dict(project=install["project"], generation=host.generation, program=digest)


def keys(value, expected):
    check(type(value) is dict and set(value) == set(expected.split()), "Unexpected proposal fields")


def bounded(n, lo, hi):
    check(type(n) is int and lo <= n <= hi, "Invalid number in proposal")


def validate(patch):
    keys(patch, "format generation project program revision changes")
    check(patch["format"] == FORMAT and type(patch["program"]) is str and
          re.fullmatch(r"[a-f0-9]{64}", patch["program"]),
          "Unrecognized provider release")
    for field in ("generation", "project"):
        value = patch[field]
        check(type(value) is str and str(uuid.UUID(value)) == value)
    bounded(patch["revision"], 1, 2**53 - 1)
    changes = patch["changes"]
    check(type(changes) is list and 0 < len(changes) <= LIMIT, "Expected 1 to 64 changes")
    last = 0
    for change in changes:
        keys(change, "id phase before after")
        number = change["id"]
        bounded(number, last + 1, LIMIT)
        last = number
        bounded(change["phase"], 1, 8)
        check(change["after"] != change["before"] and change["after"] is not None)
        for data in (change["before"], change["after"]):
            if data is None:
                continue
            keys(data, "title deps minutes")
            title = data["title"]
            check(type(title) is str and title.isprintable() and title.strip() == title and
                  0 < len(title) <= 96 and len(title.encode()) <= 384, "Invalid task text")
            bounded(data["minutes"], 1, 1440)
            deps = data["deps"]
            check(type(deps) is list and len(deps) <= 8)
            for dep in deps:
                bounded(dep, 1, number - 1)
            check(deps == sorted(set(deps)), "Expected distinct sorted earlier task numbers")
        check(change["before"] is not None or not change["after"]["title"].startswith("["),
              "New task starts with [")
    return sha256(canonical(patch).encode()).hexdigest()


def preflight(snapshot, changes):
    tasks = snapshot["tasks"].copy()
    for change in changes:
        n, phase = change["id"], change["phase"]
        check(phase <= len(snapshot["phases"]) and snapshot["phases"][phase - 1]["state"] == "Draft",
              "Only draft phases are editable")
        if change["before"] is None:
            check(n == len(tasks) + 1, "New task number changed")
            tasks.append(dict(phase=phase, reserved=0, capacity=snapshot.get("titleBytes", 108)))
        else:
            check(n <= len(tasks), "Task missing")
            task = tasks[n - 1]
            check(task["phase"] == phase and task["state"] == "Draft" and
                  all(task[k] == v for k, v in change["before"].items()), "Original task changed")
        after = change["after"]
        current = tasks[n - 1]
        check(len(after["title"].encode()) + current["reserved"] <= current.get("capacity", 108),
              "Message budget exceeded")
        check(all(tasks[d - 1]["phase"] <= phase for d in after["deps"]), "Later phase dependency")


def apply_edits(pages, scope, patch, approval):
    check(validate(patch) == approval, "Review this exact change file first")
    check(all(patch[k] == v for k, v in scope.items()) and patch["revision"] == pages.revision,
          "Stale proposal. Export a new graph")
    original = pages.home_phase()
    preflight(pages.snapshot(scope), patch["changes"])
    for change in patch["changes"]:
        n, phase, after = change["id"], change["phase"], change["after"]
        before = change["before"]
        if before is None:
            if pages.home_phase() != phase:
                pages.select(phase)
            pages.click("add", after["title"])
            before = dict(title=after["title"], minutes=15, deps=[])
        task = pages.click("open", n)
        check(task["rows"][0] == dict(label=f"#{n}  Draft", value=before["title"]) and "edit" in pages.offered)
        if before["title"] != after["title"]:
            pages.click("edit", after["title"])
        if before["minutes"] != after["minutes"]:
            pages.click("settings")
            pages.click("minutes", after["minutes"])
            pages.click("task")
        if before["deps"] != after["deps"]:
            pages.edit_links(before["deps"], after["deps"])
        pages.click("home")
    if pages.home_phase() != original:
        pages.select(original)


def include_timing(snapshot, checkpoint, program):
    """Read structured fields at the exported revision. Never parse display labels or load messages."""
    check(checkpoint == checkpoint.resolve(strict=True) and checkpoint.is_file()
          and checkpoint.with_name("checkpoint.initialized").is_file(), "Missing plan checkpoint")
    info = checkpoint.lstat()
    check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.geteuid())
    tasks = snapshot["tasks"]
    results = [dict(work=0, checks=0, gates=0, rework=0, pending=0, spans=[]) for _ in tasks]
    starts = {}
    with closing(sqlite3.connect(checkpoint.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        team = checkpoint_team(db, program)
        check(team["revision"] == snapshot["revision"], "Team changed. Export again")
        ids = db.execute("SELECT number, data FROM task ORDER BY number LIMIT 65").fetchall()
        check(len(ids) == len(tasks) <= LIMIT)
        for task, (n, record) in zip(tasks, ids):
            data = json.loads(record)
            check(n == task["id"] == data["n"] and task["title"] == data["text"]
                  and task["attempt"] == data["ordinal"] and task["phase"] == data["phase"])
        # A single bounded scan covers every stage in this installation.
        bound = stage_limit(operation_limit(program))
        rows = db.execute("""SELECT task,ordinal,kind,slot,state,started,ended FROM stage_run
                             WHERE task>0 AND kind!='start' ORDER BY rowid LIMIT ?""", (bound + 1,))
        busy_until = {}
        for i, (n, attempt, kind, slot, state, started, ended) in enumerate(rows):
            check(i < bound and 1 <= n <= len(tasks) and 1 <= attempt <= tasks[n - 1]["attempt"])
            gates = ("owner", "decide", "build", "land", "command")
            check(kind in ("work", "verify", "review", "test", "lead", *gates))
            check(0 <= slot <= len(snapshot["roles"]) and (slot == 0) == (kind in gates))
            check(re.fullmatch("[a-z]{1,16}", state) and type(started) is int)
            check(ended is None or type(ended) is int)
            item = results[n - 1]
            # A clock change between individually valid stages can make a
            # serial route look concurrent. Keep the samples, omit the total.
            for key in (("task", n), ("slot", slot)):
                if key in busy_until and busy_until[key] > started:
                    item["incomplete"] = True
                busy_until[key] = ended if ended is not None else started
            phase = tasks[n - 1]["phase"]
            starts[phase] = min(starts.get(phase, started), started)
            seconds = None if ended is None or ended < started else ended - started
            span = dict(kind=kind, attempt=attempt, slot=slot, seconds=seconds, state=state, offset=started)
            item["spans"].append(span)
            if ended is None:
                item["pending"] += 1
            elif seconds is None:
                span["unavailable"] = True
            else:
                item["work" if kind == "work" else "checks" if slot else "gates"] += seconds
                if kind == "work" and attempt < tasks[n - 1]["attempt"]:
                    item["rework"] += seconds
    for task, timing in zip(tasks, results):
        if task["state"] == "Accepted":
            expected = ["work", *pipeline_stages(team, task)]
            completed = [s["kind"] for s in timing["spans"]
                         if s["attempt"] == task["attempt"] and s["state"] == "passed"]
            deps = set(task["deps"])
            if snapshot["phases"][task["phase"] - 1]["barrier"]:
                deps.update(t["id"] for t in tasks if t["phase"] < task["phase"])
            if (completed != expected or not timing["spans"]
                    or any(busy_until.get(("task", n), float("inf")) > timing["spans"][0]["offset"]
                           for n in deps)):
                timing["incomplete"] = True
        # Compare concurrent stages within a phase without exporting wall-clock times.
        for span in timing["spans"]:
            span["offset"] -= starts[task["phase"]]
        task["timing"] = timing


def render(snapshot):
    # No provider-controlled value enters the HTML parser as markup.
    html = (HERE / "designer.html").read_text()
    css = (HERE / "designer.css").read_text()
    js = (HERE / "designer.js").read_text()
    js = js.replace("/*PROFILE_JS*/", (HERE / "profile.js").read_text())
    for asset in ("checks", "guidebook"):
        css = css.replace(f"/*{asset.upper()}_CSS*/", (HERE / f"{asset}.css").read_text())
        js = js.replace(f"/*{asset.upper()}_JS*/", (HERE / f"{asset}.js").read_text())
    html = html.replace("<!--GUIDEBOOK-->", (HERE / "guidebook.html").read_text())
    html = html.replace("/*STYLE*/", css)
    html = html.replace("/*SCRIPT*/", js)
    return html.replace("/*PLAN*/", canonical(snapshot).replace("<", r"\u003c")).encode()


def unique(pairs):
    check(len(pairs) == len(dict(pairs)), "Duplicate keys")
    return dict(pairs)


def run(args):
    if args.command != "export":
        with args.changes.open("rb") as stream:
            raw = stream.read(131073)
        check(len(raw) <= 131072, "Oversized change file")
        patch = json.loads(raw.decode("utf8"), object_pairs_hook=unique)
        approval = validate(patch)
        if args.command == "review":
            print(json.dumps(patch, indent=2, sort_keys=True))
            print("Approval SHA-256", approval)
            return
        check(args.approve == approval, "Review this exact change file first")
    sys.path[:0] = [str(HERE), str(HERE.parents[1])]
    try:
        from control import SourceViews
        from scripts.extensions.provider_lab.session_host import Host
        from scripts.extensions.provider_lab.session_views import SessionViews
    finally:
        del sys.path[:2]
    check(args.operator == args.operator.resolve(strict=True), "Use the absolute canonical operator directory")
    with closing(Host(args.operator, cli="/usr/bin/false")) as host:
        program = host.db.execute("SELECT program FROM installation").fetchone()[0]
        check(recognized(program), "Unrecognized provider release")
        scope = identity(host, sha256(program).hexdigest())
        registry = SourceViews if host._has("whitewh_control") else SessionViews
        pages = Pages(registry([host]).request, title_bytes=384 if host.text_bytes(program) == 1024 else 108,
                      operations=operation_limit(program))
        if args.command == "apply":
            apply_edits(pages, scope, patch, approval)
            print("Applied draft changes", len(patch["changes"]), "at revision", pages.revision)
            return
        check(args.output.suffix == ".html" and not args.output.exists(), "Choose a new .html file")
        snapshot = pages.snapshot(scope)
        with host._lock(seconds=1):
            check(identity(host, scope["program"]) == scope, "Installation changed. Export again")
            include_timing(snapshot, host.state_dir / "checkpoint", program)
            if args.measurements:
                sys.path.insert(0, str(HERE))
                try:
                    import measurements
                    snapshot["measurements"] = measurements.inspect(host)
                finally:
                    sys.path.pop(0)
        document = render(snapshot)
        with os.fdopen(os.open(args.output, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as file:
            file.write(document)
        print("Exported revision", pages.revision)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("export", "review", "apply"):
        cmd = commands.add_parser(name)
        if name != "review":
            cmd.add_argument("--operator", type=Path, required=True)
        if name == "export":
            cmd.add_argument("--output", type=Path, required=True)
            cmd.add_argument("--measurements", action="store_true", help="Include the latest 64 measured builds")
        else:
            cmd.add_argument("--changes", type=Path, required=True)
        if name == "apply":
            cmd.add_argument("--approve", required=True)
    try:
        run(parser.parse_args())
    except Exception as error:
        # Never echo storage paths, command values or protocol details into
        # unattended logs. Only messages authored here are safe to display.
        print(str(error) if isinstance(error, Refused) else "Cannot complete the request",
              "Check the plan and audit. Earlier edits may have committed.", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
