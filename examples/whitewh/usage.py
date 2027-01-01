"""Private source-operator summaries and reviewed, offline WhiteWh reports."""

from collections import Counter
import datetime
import json
import os
from pathlib import Path
import subprocess
import sys
import time

if __package__:
    from . import attention, configure, resume
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import attention
        import configure
        import resume
    finally:
        sys.path.pop(0)


control = attention.control
require = attention.require
FORMAT = "whitewh.usage/1"
LIMIT = 32768
MAX_COUNT = 2**53 - 1
BUCKETS = {
    "input": "Input", "uncached_input": "Uncached input", "cache_read": "Cache read",
    "cache_write": "Cache write", "output": "Output", "reasoning": "Reasoning", "requests": "Requests",
}
ACTIVITY = {
    "idle": "Idle", "busy": "Working", "background": "Background", "unknown": "State unknown",
    "approval": "Approval needed", "input": "Input needed", "error": "Session error",
    "attention": "Needs attention", "stopped": "Stopped", "waiting": "Waiting on a peer",
    "unstarted": "On demand", "pending": "Unconfirmed start", "retired": "Retired",
    "unavailable": "No response", "unverified": "Identity unverified",
}
COVERAGE = {
    "complete": "Reported", "partial": "Partial", "missing": "No total",
    "shared": "Shared conversation", "none": "Unavailable",
}
QUEUE = {
    "command": "Unresolved commands", "notification": "Unresolved notices",
    "delivery": "Uncertain deliveries", "git_unknown": "Unconfirmed Git changes",
    "missing": "Missing reservations", "pending": "Pending reservations", "error": "Team errors",
    "exhausted": "Grant limit reached", "held": "Held tasks", "files": "File reviews",
    "slot": "Unavailable slots", "question": "Member questions", "parked": "Waiting conditions",
    "build": "Build reviews", "phase_build": "Held phase builds",
    "land": "Merge reviews", "owner": "Owner verdicts", "command_check": "Command checks",
    "decide": "Self-checks", "recommendation": "Pipeline proposals", "inbox": "Lead inbox",
    "delayed": "Delayed requests", "budget": "Time limits reached", "plan": "Plan reviews",
    "draft": "Draft phases", "paused": "Team paused",
}
NEEDS_ATTENTION = {"approval", "input", "attention", "error"}
NO_INSPECTION = {"unstarted", "pending", "retired", "unavailable", "unverified"}


def count(value):
    return type(value) is int and 0 <= value <= MAX_COUNT


def activity(summary):
    state = summary.get("activity")
    phase = summary.get("phase")
    if (state == "ended" or summary.get("runtime_state") == "stopped"
            or summary.get("process_state") == "exited"):
        return "stopped"
    if phase in ("approval", "input", "error"):
        return phase
    if state == "idle":
        wait = summary.get("coordination_wait")
        if isinstance(wait, dict) and count(wait.get("count")) and wait["count"]:
            return "waiting"
    return state if state in ("idle", "background", "busy", "attention") else "unknown"


def project(summary, slot, origin, member):
    """Keep only fixed activity labels and explicit conversation counters."""
    if (type(summary.get("schema")) is not int or summary["schema"] != 1
            or summary.get("tracked") is not True or summary.get("agent") != slot["agent"]
            or any(summary.get(k) != origin[k] for k in ("name", "session_id", "run_id", "conversation_id"))
            or any(key in slot and summary.get(field) != slot[key]
                   for key, field in (("account", "account_id"), ("model", "model"), ("effort", "effort")))):
        return
    member["activity"] = activity(summary)
    usage = summary.get("session_usage")
    if not isinstance(usage, dict) or usage.get("scope") != "conversation" or usage.get("status") != "ok":
        return
    totals = usage.get("totals")
    if not isinstance(totals, dict):
        return
    values = {k: totals[k] for k in (*BUCKETS, "total") if k != "requests" and count(totals.get(k))}
    if count(usage.get("requests")):
        values["requests"] = usage["requests"]
    valid = all(count(totals[k]) for k in totals if k in BUCKETS or k == "total")
    if usage.get("partial") is not False or not valid:
        coverage = "partial"
    else:
        coverage = "complete" if "total" in values else "missing"
    member.update(coverage=coverage, counts=values)


class _Reader(control.WatchHost):
    """Use the host's route and CLI pins without opening or upgrading a writable Host."""

    cli_timeout = 3

    def __init__(self, root, db, saved):
        control.session_host._OwnerCLI.__init__(self, saved["cli"])
        self.root, self.db = root, db
        self.store_pin = (root / "operator.db").lstat()
        self.cli_pin = Path(self.cli).lstat()
        require(control.executable(self.cli) == saved["cli_sha"], "changed_cli")
        self.check_pins()
        self._read_deadline = time.monotonic() + 20


def _member(host, install, sessions, index, key, target, member):
    """Read exactly one confirmed, current, checkpoint-bound session, if any."""
    machine = target["machine"]
    slot, = target["slots"]
    member.update(attached="existing" in slot, activity="unverified", coverage="none", counts={})
    starts = host.db.execute(
        """SELECT request,handle,state,name,origin,problem,generation,program_digest FROM effects
           WHERE op='start' AND target=? AND slot=0 LIMIT 2""", (key,)).fetchall()
    handle = sessions.get(str(index))
    if not starts and handle is None:
        member["activity"] = "unstarted"
        return
    if len(starts) != 1:
        return
    start = starts[0]
    if start["state"] != "confirmed":
        member["activity"] = "pending"
        return
    if start["problem"]:
        member["activity"] = "retired"
        return
    if (not configure.whitewh.valid_id(handle) or start["handle"] != handle
            or start["generation"] != install["generation"] or start["program_digest"] != install["digest"]):
        return
    owner = host.db.execute("SELECT alias,attempted,closed,grant_id FROM owners WHERE machine=?", (machine,)).fetchone()
    require(owner and owner["alias"] == target.get("alias") and owner["attempted"] == 1
            and owner["closed"] == 0 and control.session_host._id(owner["grant_id"]), "inactive_owner")
    origin = json.loads(start["origin"], object_pairs_hook=control.unique)
    if not origin.get("conversation_id"):
        member["activity"] = "pending"
        return
    if (not control.session_host._native_origin(origin, slot["agent"]) or origin["machine_id"] != machine
            or origin["name"] != start["name"] or (origin != slot["existing"] if "existing" in slot
                                                    else origin["launch_id"] != start["request"])):
        return
    try:
        summary = host._call(machine, ["inspect", origin["name"], "--summary"])
    except (OSError, RuntimeError, subprocess.SubprocessError, ValueError):
        member["activity"] = "unavailable"
    else:
        project(summary, slot, origin, member)
    return slot["agent"], origin["conversation_id"]


def collect(root, generation=None):
    """Keep the original usage snapshot and its reviewed JSON contract."""
    return _collect(root, generation, include_plan=False)[0]


def _collect(root, generation, *, include_plan):
    """Take a bounded point-in-time reading. Any change to the operator discards the collection."""
    require(sys.platform == "linux", "linux_required")
    root = control.canonical(str(root))
    journal = root / "operator.db"
    pins = {journal: attention.stamp(journal)}
    team, queue = {}, Counter()
    plan = None
    captured = int(time.time())
    with attention.snapshot(journal, operator=True) as db:
        attention.inspect(root, team, captured, lambda kind, **_: queue.update([kind]))
        require(team["status"] == "active" and (generation is None or generation == team["generation"]),
                "inactive_or_changed")
        install = attention.one(db, "SELECT * FROM installation")
        saved = attention.one(db, "SELECT * FROM whitewh_control")
        envelope, pairs = json.loads(install["targets"], object_pairs_hook=control.unique)
        require(install["generation"] == team["generation"] and install["digest"] == team["programSha256"]
                and envelope == control.session_host.Host.session_envelope(install["program"])
                and 3 <= len(pairs) <= 16, "wrong_installation")
        host = _Reader(root, db, saved)
        directory = host.state_dir
        checkpoint = directory / "checkpoint"
        sessions = {}
        if "revision" in team:
            for path in (checkpoint, directory / "checkpoint.initialized"):
                pins[path] = attention.stamp(path, private=False)
            with attention.snapshot(checkpoint) as store:
                data = configure.checkpoint_team(store, install["program"])
                sessions = data["sessions"]
                require(data["revision"] == team["revision"] and len(sessions) <= len(pairs)
                        and (data["targets"] == [k for k, _ in pairs] or not sessions), "changed_checkpoint")
                if include_plan:
                    # The optional projection must come from this same verified revision.
                    # Keep store, identity and stability checks outside the fallback.
                    try:
                        plan = _phone_plan(store, data)
                    except (ValueError, KeyError, TypeError, IndexError):
                        pass

        def check():
            host.check_pins()
            require(time.time() < install["expires"] and all(
                attention.stamp(p, private=p == journal) == pin for p, pin in pins.items()), "changed_operator")

        members, identities = [], []
        for i, (key, target) in enumerate(pairs, 1):
            check()
            member = {}
            identities.append(_member(host, install, sessions, i, key, target, member))
            members.append(member)
        check()
        # A conversation may appear under several native identities. Suppress every copy.
        seen = Counter(identities)
        for identity, member in zip(identities, members):
            if identity and seen[identity] > 1 and member["activity"] not in NO_INSPECTION:
                member.update(coverage="shared", counts={})
    final, after = {}, Counter()
    attention.inspect(root, final, captured, lambda kind, **_: after.update([kind]))
    require(final == team and queue == after, "changed_operator")
    check()
    report = dict(format=FORMAT, captured=captured, remaining=team["remaining"], attention=dict(queue), members=members)
    return report, plan


_STAGES = {
    "work": "Work", "verify": "Self-check", "review": "Review", "test": "Test", "lead": "Lead",
    "build": "Build", "command": "Command", "land": "Land", "decide": "Owner decision", "owner": "Manual build",
}
_STATES = {
    "queued": "Queued", "starting": "Opening session", "running": "Running", "parked": "Parked",
    "held": "Held", "gate": "Waiting", "accepted": "Accepted",
}


def _phone_plan(store, data):
    """Only fixed labels and bounded numbers. Never interpolate a title, pipeline name or stage result."""
    _, meta, tasks = attention._draft(store)
    require(meta == data)
    phases = data["phases"]
    require(1 <= len(phases) <= 8)
    rows = [[] for _ in phases]
    accepted = Counter()
    for n, task in tasks.items():
        phase = attention.number(task["phase"], len(phases))
        slot = attention.number(task["owner"], len(data["roles"]))
        attempt = attention.number(task["ordinal"], 10)
        stages = configure.whitewh.pipeline_stages(data, task)
        require(type(stages) is list and len(stages) <= 5 and len(set(stages)) == len(stages)
                and "work" not in stages)
        route = [_STAGES[kind] for kind in ("work", *stages)]
        index = attention.number(task["index"], len(route), 0)
        state = task["state"]
        require((state == "accepted") == (index == len(route)))
        status = _STATES[state]
        if not phases[phase - 1]["released"]:
            require(state == "queued" and not index)
            status = "Draft"
        elif state == "accepted":
            accepted[phase] += 1
        else:
            status += " / " + route[index]
        if state == "gate":
            require(index > 0 and data["gate"]["kind"] == stages[index - 1])
        rows[phase - 1].append(
            f'<li><div><strong>Task #{n}</strong> / attempt {attempt} / author slot {slot}'
            f'<p class="small">{" → ".join(route)}</p></div><b>{status}</b></li>')

    closing = data.get("close_after_build")
    if closing is not None:
        build = tasks[attention.number(closing["task"], len(tasks))]
        require(build["pipeline"] == attention.FREE_BUILD and not data["paused"] and not data["error"]
                and build["phase"] == closing["phase"] == configure.whitewh.latest_plan(data)
                and build["ordinal"] == closing["attempt"] and closing["count"] == len(tasks)
                and build["state"] in ("queued", "starting", "running", "gate"))
    returned = attention.number(data["returns"], 1024, 0)
    total = (f"{sum(accepted.values())} of {len(tasks)} task{'s' if len(tasks) != 1 else ''} accepted"
             f" / {returned} return{'s' if returned != 1 else ''}")
    sections = []
    for i, (phase, items) in enumerate(zip(phases, rows), 1):
        require(type(phase.get("closed", False)) is bool)
        mode = "Free" if phase.get("free") else "Standard"
        state = "Released" if phase["released"] else "Draft"
        if phase["released"] and phase.get("free"):
            if phase.get("closed"):
                state = "Intake closed"
            elif closing and closing["phase"] == i:
                state = f'Close pending after build #{build["n"]}'
            else:
                state = "Open / queue empty" if accepted[i] == len(items) else "Open"
        heading = f"Phase {i} / {mode} / {state} / {accepted[i]} of {len(items)} accepted"
        contents = '<ul class="queue">' + "".join(items) + "</ul>" if items else "<p>No tasks</p>"
        expanded = " open" if accepted[i] < len(items) else ""
        sections.append(f"<details{expanded}><summary>{heading}</summary>{contents}</details>")
    return total, (f'<div class="section-title"><h2>Plan and pipelines</h2><span class="small">{total}</span></div>'
                   f'<section class="panel">{"".join(sections)}</section>')


def validate(report):
    """Reject additional data even if it would not be visible in the HTML."""
    require(isinstance(report, dict) and set(report) == {"format", "captured", "remaining", "attention", "members"}
            and report["format"] == FORMAT)
    attention.number(report["captured"], 253402300799)
    attention.number(report["remaining"], control.MAX_OPERATIONS, 0)
    queue = report["attention"]
    require(isinstance(queue, dict) and set(queue) <= QUEUE.keys()
            and all(count(v) and v for v in queue.values()) and sum(queue.values()) <= 200)
    require(isinstance(report["members"], list) and 3 <= len(report["members"]) <= 16)
    for row in report["members"]:
        require(isinstance(row, dict) and set(row) == {"activity", "coverage", "counts", "attached"}
                and type(row["attached"]) is bool and row["activity"] in ACTIVITY and row["coverage"] in COVERAGE)
        counts, coverage = row["counts"], row["coverage"]
        require(isinstance(counts, dict) and set(counts) <= {*BUCKETS, "total"}
                and all(count(n) for n in counts.values())
                and (coverage != "complete" or "total" in counts)
                and (coverage != "missing" or "total" not in counts)
                and (coverage not in ("none", "shared") or not counts)
                and (row["activity"] not in NO_INSPECTION or coverage == "none"))
    require(len(control.encode(report)) <= LIMIT, "oversize_report")


STYLE = """
*{box-sizing:border-box}
:root{color-scheme:dark;--base:#0d1219;--panel:#151e29;--line:#2c3949;--muted:#a9b8cb;
--ink:#f4f8fc;--mint:#73e5c4;--amber:#ffd598;--blue:#a6cfff}
body{margin:0;color:var(--ink);background:var(--base);font:15px/1.5 system-ui,sans-serif;
font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
main{width:min(1024px,92%);margin:auto;padding-bottom:48px}
header,.section-title,.metric,.queue li,summary{display:flex;align-items:center;justify-content:space-between;gap:12px}
header{padding:24px 0;border-bottom:1px solid var(--line);font-size:14px}
.brand{font-size:19px;letter-spacing:-.7px;font-weight:750;display:flex;gap:10px;align-items:center}
.logo{display:flex;align-items:center;gap:3px;transform:skew(-12deg)}
.logo i{width:5px;height:20px;background:var(--mint);border-radius:1px}
.logo i:nth-child(2){height:13px}
h1,h2,h3,p,ul,dl,dd{margin:0}
h1{font-size:clamp(30px,5vw,47px);letter-spacing:-.045em;line-height:1.13}
h2{font-size:21px;letter-spacing:-.035em}
h3{font-size:16px;letter-spacing:-.02em}
small,.small,time,dt,footer{font-size:13px;color:var(--muted)}
.top{display:flex;align-items:end;justify-content:space-between;gap:8px;flex-wrap:wrap;margin:32px 0 24px}
.section-title{margin:30px 0 12px}
.panel{padding:24px;border:1px solid var(--line);border-radius:16px;background:var(--panel);min-width:0}
.grid{display:grid;grid-template-columns:1.4fr 1fr;gap:16px}
.label{font-size:12px;letter-spacing:.1em;text-transform:uppercase;font-weight:650;color:var(--muted)}
.hero{background:linear-gradient(115deg,#183432,#15212d 89%);border-color:#32514f;display:flex;flex-direction:column}
.hero .label,.mint{color:var(--mint)}
.amount{font-size:clamp(30px,5vw,52px);font-weight:680;line-height:1.16;letter-spacing:-.055em;margin:10px 0}
.hero p{margin:0 0 22px;color:#c5d6da}
.meter{height:6px;border-radius:4px;background:#344354;overflow:hidden}
.meter span{display:block;height:100%;background:var(--mint)}
.hero .meter{margin-top:auto;margin-bottom:10px}
.queue{list-style:none;padding:0;margin-top:8px}
.queue li{font-size:14px;padding:8px 0;border-bottom:1px solid var(--line)}
.queue li:last-child{border:0;padding-bottom:0}
.queue b{color:var(--amber)}
.members{display:grid;gap:12px;grid-template-columns:repeat(2,minmax(0,1fr))}
.member{padding:18px 20px}
.badge{font-size:12px;font-weight:600;line-height:1.3;color:var(--muted);background:#263343;
border-radius:30px;padding:5px 10px;text-align:center}
.warm{color:var(--amber);background:#3e3024}
.live{color:var(--mint);background:#173936}
.usage{margin:18px 0 9px;display:flex;align-items:baseline;gap:9px;flex-wrap:wrap}
.usage strong{font-size:26px;letter-spacing:-.04em}
.usage strong.long,.amount.long{font-size:20px}
.usage small{margin-left:auto}
details{border-top:1px solid var(--line);margin-top:16px;padding-top:12px}
summary{cursor:pointer;color:var(--blue);font-size:14px}
summary::after{content:"+";font-size:18px;line-height:1}
details[open] summary::after{content:"−"}
summary:focus-visible{outline:2px solid var(--mint);outline-offset:3px}
dl{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:10px;margin-top:12px}
footer{padding-top:18px;border-top:1px solid var(--line);margin-top:24px}
footer p+p{margin-top:8px}
@media(max-width:700px){
.grid,.members{grid-template-columns:minmax(0,1fr)}
.top{margin:24px 0 18px;flex-direction:column;align-items:start;gap:4px}.section-title{flex-wrap:wrap;gap:4px}
.panel{padding:18px}header{padding:16px 0}.amount{font-size:36px}
}
"""


def meter(value, total):
    percent = 100 * value / total if total else 0
    return f'<div class="meter" aria-hidden="true"><span style="width:{percent:.2f}%"></span></div>'


def amount(value, base=""):
    if value is None:
        return f'<strong class="{base}">—</strong>'
    size = " long" if value >= 10**10 else ""
    return f'<strong class="{base}{size}">{value:,}</strong>'


def member_html(index, row, peak):
    state, coverage, values = row["activity"], row["coverage"], row["counts"]
    label = "Existing slot" if row["attached"] else "Fresh slot"
    tone = "warm" if state in NEEDS_ATTENTION else "live" if state in ("busy", "background") else ""
    total = values.get("total")
    detail = ""
    if any(k in values for k in BUCKETS):
        entries = "".join(f"<div><dt>{v}</dt><dd>{values[k]:,}</dd></div>"
                          for k, v in BUCKETS.items() if k in values)
        detail = f"<details><summary>Reported counters</summary><dl>{entries}</dl></details>"
    bar = meter(total, peak) if coverage == "complete" else ""
    return f"""<article class="panel member">
    <div class="metric"><div><h3>Slot {index:02d}</h3><small>{label}</small></div>
    <span class="badge {tone}">{ACTIVITY[state]}</span></div>
    <div class="usage">{amount(total)}<span class="small">tokens</span><small>{COVERAGE[coverage]}</small></div>
    {bar}{detail}</article>"""


def render(report):
    """Emit only reviewed counters, a time stamp and vocabulary from this file."""
    return _render(report, "")


def phone_snapshot(root: Path, generation: str) -> tuple[str, str]:
    """Return a review summary and the exact offline HTML. The launcher owns the save decision."""
    require(isinstance(generation, str) and generation, "inactive_or_changed")
    report, plan = _collect(root, generation, include_plan=True)
    if plan is None:
        message = "Plan overview unavailable. Only usage and attention are included."
        section = f'<div class="section-title"><h2>Plan and pipelines</h2></div><p>{message}</p>'
    else:
        progress, section = plan
        message = f"{progress}. Includes phases, task numbers, stages, attempts and author slots."
    html = _render(report, section).decode("utf-8")
    members = report["members"]
    alerts = sum(member["activity"] in NEEDS_ATTENTION for member in members)
    complete = sum(member["coverage"] == "complete" for member in members)
    items = sum(report["attention"].values())
    review = (f"Usage totals for {complete} of {len(members)} slots, {items} team item{'s' if items != 1 else ''}, "
              f"{alerts} session alert{'s' if alerts != 1 else ''}.")
    return f"{message}\n{review}", html


def _render(report, section):
    validate(report)
    captured = datetime.datetime.fromtimestamp(report["captured"], datetime.timezone.utc)
    rows, queue = report["members"], report["attention"]
    totals = [m["counts"]["total"] for m in rows if m["coverage"] == "complete"]
    peak = max(totals, default=0)
    cards = "".join(member_html(i, row, peak) for i, row in enumerate(rows, 1))
    alerts = sum(m["activity"] in NEEDS_ATTENTION for m in rows)
    items = sum(queue.values())
    remaining = report["remaining"]
    checks = "".join(f"<li>{label}<b>{queue[key]}</b></li>" for key, label in QUEUE.items() if key in queue)
    if not checks:
        checks = '<li class="small">No team items recorded</li>'
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>WhiteWh | Session usage</title><style>{STYLE}</style></head>
<body><main><header><span class="brand"><span class="logo" aria-hidden="true"><i></i><i></i><i></i></span>
WhiteWh</span><span class="small">Offline snapshot</span></header>
<div class="top"><h1>Session usage</h1>
<time datetime="{captured.isoformat()}">{captured:%d %b %Y, %H:%M:%S UTC}</time></div>
<div class="grid"><section class="panel hero"><h2 class="label">Reported tokens</h2>
{amount(sum(totals) if totals else None, "amount")}
<p>Complete conversation totals only. Existing sessions include earlier work.</p>
{meter(len(totals), len(rows))}
<div class="metric"><strong>{len(totals)} of {len(rows)} slots counted</strong>
<span class="small">Coverage</span></div></section>
<section class="panel"><div class="metric"><h2>Attention</h2>
<span class="small">{items} team item{'' if items == 1 else 's'}</span></div>
<ul class="queue">{checks}<li>Session alerts<b>{alerts}</b></li></ul></section></div>
{section}<div class="section-title"><h2>Member slots</h2><span class="small">
{remaining} operator action{'' if remaining == 1 else 's'} left</span></div>
<div class="members">{cards}</div>
<footer><p>Bars compare complete totals with the largest reported conversation. A dash means no total is available.
Shared conversations and partial readings are excluded from the sum. Counters can overlap.</p>
<p>Counts cover the conversation, exclude subagents and cannot measure individual tasks or cost.
Team items can overlap. Session alerts count requests for input or approval, errors and attention states.
Missing readings may hide additional alerts.</p></footer></main></body></html>""".encode()


def _path(value, *, new=False):
    path = control.canonical(value, new=new)
    control.private(path.parent)
    control.outside_checkout(path)
    require(not any(os.path.lexists(parent / "operator.db") for parent in path.parents), "separate_storage")
    return path


def execute(args):
    reviewing = args.action == "review"
    snapshot = _path(args.snapshot, new=reviewing)
    if reviewing:
        report = collect(args.operator, args.generation)
    else:
        raw = control.read(snapshot, LIMIT)
        report = json.loads(raw, object_pairs_hook=control.unique)
        require(raw == control.encode(report), "changed_snapshot")
    html = render(report)
    digest = control.digest(html)
    if reviewing:
        resume.publish(snapshot, control.encode(report))
        return dict(report=report, reportSha256=digest)
    require(args.expect == digest, "changed_report")
    resume.publish(_path(args.output, new=True), html)
    return dict(status="exported", reportSha256=digest)


def main(argv=None):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    review = actions.add_parser("review", allow_abbrev=False, help="Collect a private redacted snapshot")
    review.add_argument("--operator", required=True)
    review.add_argument("--generation", help="Require this installation generation")
    review.add_argument("--snapshot", required=True)
    export = actions.add_parser("export", allow_abbrev=False, help="Write the reviewed HTML offline")
    export.add_argument("--snapshot", required=True)
    export.add_argument("--expect", required=True, help="Reviewed reportSha256")
    export.add_argument("--output", required=True)
    try:
        result = execute(parser.parse_args(argv))
    except Exception as error:
        # Never echo storage paths, native errors, raw summaries or targets.
        code = str(error) if isinstance(error, (attention.Invalid, control.Refused)) else "unavailable"
        print(control.encode(dict(error=code)).decode(), file=sys.stderr)
        return 2
    print(control.encode(result).decode())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
