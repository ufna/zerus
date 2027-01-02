"""Show a private WhiteWh operator in Zerus through the standard display socket."""

import argparse
from concurrent.futures import Future
from contextlib import closing
import json
import os
from pathlib import Path
import stat
import sys
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import console_gate
    import console_history
    import control
    import usage
    from control import require
    from scripts.extensions.provider_lab import display_socket as gateway, views
finally:
    del sys.path[0]

PANEL = "whitewh.operator"
TEAM = control.PAGE["provider"]


def _row(label, value):
    return {"label": label, "value": str(value)}


def _action(key, label):
    return {"id": key, "label": label}


def _tool_summary(report, phase):
    if report is None:
        return "Check unavailable. Verify the pending Build and recipe, then restart the console."
    if phase == "checking":
        return "Checking prerequisites. Refresh this page for the result."
    if phase == "failed":
        return "Tool check interrupted. Choose Recheck tools to try again."
    missing = sum(item["status"] == "missing" for item in report["issues"])
    rejected = len(report["issues"]) - missing
    status = f"{missing} missing / {rejected} rejected" if report["issues"] else "File checks passed"
    return f"{phase} check for task #{report['task']} / attempt {report['attempt']} / {status}"


def _tool_rows(report, page, phase):
    # Only the tool check's fixed dependencies, step numbers and advice are public.
    rows = [_row("Local build tools", _tool_summary(report, phase))]
    if report is None:
        return rows, False
    rows.append(_row("Recipe SHA-256", report["recipeSha256"]))
    if phase in ("checking", "failed"):
        return rows, False
    rows.append(_row("Recipe steps", "Step 0 is the build. Test suite numbers start at 1 in recipe order."))
    start = page * 9
    for item in report["issues"][start:start + 9]:
        label = "Step" if len(item["steps"]) == 1 else "Steps"
        steps = ", ".join(map(str, item["steps"]))
        rows.append(_row(f"{item['name']} / {item['status']}", f"{label} {steps}. {item['offer']}"))
    return rows, len(report["issues"]) > start + 9


def _inspect_tools(check, result):
    # No operator connection or lease is shared with this file-only worker.
    try:
        report = check()
    except Exception:
        report = None
    result.set_result(report)


def installation(owner, generation):
    require(owner.generation == generation, "different_installation")
    saved = owner.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (generation,)).fetchone()
    require(saved and saved["binding"] == control.binding(
        owner, saved["cli"], saved["cli_sha"], saved["scope_sha"]), "changed_installation")
    program, digest = owner.db.execute("SELECT program,digest FROM installation").fetchone()
    require(control.recognized(program) and control.digest(program) == digest, "changed_program")


class Console:
    """One trusted source installation. The existing ticket ledger binds both pages separately."""

    def __init__(self, owner, generation, *, gate=None, expected=None, snapshot=None, tools=None, stop=None):
        installation(owner, generation)
        require(tools is None or (gate is None and expected is None), "separate_tool_check")
        self.tools = console_gate.ToolCheck(owner, *tools) if tools else None
        self.tool_phase, self.tool_pending = "Startup", None
        self.owner, self.db, self.host = owner, owner.db, self
        self.generation = generation
        self.activation = PANEL + "/" + generation
        self.current_page = "home"
        self.page = 0
        self.snapshot = snapshot
        self.stop = stop
        if snapshot is not None:
            usage.validate(snapshot)
        self.job = None
        self.gate = gate
        self.proposal = None
        if gate:
            proposal = gate.plan()
            require(proposal["generation"] == generation and proposal["scopeSha256"] == expected
                    and gate.operator == owner.root, "different_proposal")
            self.proposal = proposal
        else:
            require(expected is None, "missing_proposal")
        self.team = control.SourceViews([owner])
        require(list(self.team.registry) == [TEAM], "wrong_provider")
        self.panel = views.Views(self, None, [PANEL])
        self.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_console(
            generation TEXT, approval TEXT, request TEXT UNIQUE, stamp INTEGER,
            kind TEXT, result TEXT, PRIMARY KEY(generation, approval))""")

    def current(self, name, project):
        return self.activation

    def active(self, token):
        return (token == self.activation and self.owner.active(self.generation)
                and not control.session_update.pending(self.owner))

    def row(self, sql, *args):
        return self.db.execute(sql, args).fetchone()

    def tool_report(self):
        """Under the panel lease, publish only against the original gate and recipe."""
        ready = self.tool_pending is not None and self.tool_pending.done()
        # A check that finishes during validation must wait until the next
        # read, so its recipe and gate are always validated after completion.
        report = self.tools.current(self.owner)
        if ready:
            result = self.tool_pending.result()
            self.tool_pending = None
            if report is not None and result is not None:
                self.tools.report = report = dict(report, **result)
                self.tool_phase = "Latest"
            else:
                self.tool_phase = "failed"
        return report

    def request(self, req):
        require(self.stop is None or not self.stop.is_set(), "closing")
        installation(self.owner, self.generation)
        if req == {"op": "list"}:
            return dict(providers=[TEAM, PANEL] if self.active(self.activation) else [])
        require(type(req) is dict, "unsupported")
        if req.get("provider") == TEAM:
            if req == dict(op="groups", provider=TEAM):
                req = dict(req, notices="1")
            result = self.team.request(req)
            if req["op"] == "view" and "view" in result:
                for item in result["view"]["rows"]:
                    if item["label"] == "Build ticket":
                        item["value"] = "Private. Use the source operator."
            return result
        # A second display can ask about a lost reply. Do not let it observe
        # the pending token before the operator's reservation can commit.
        with self.owner._lock(seconds=1):
            self.owner._current()
            if self.tools and req == dict(op="groups", provider=PANEL):
                if not self.active(self.activation):
                    return {"status": "unavailable"}
                report = self.tool_report()
                notices = []
                if report and (report["issues"] or self.tool_phase == "failed"):
                    notices.append(_tool_summary(report, self.tool_phase) + ". Open Build tools.")
                return dict(generation=self.generation, groups=[], notices=notices)
            report = self.panel.request(req)
        if (req.get("op") == "command" and req.get("id") == "start"
                and report == {"status": "applied"}):
            # Start only after the SDK has committed its command receipt.
            self.job = threading.Thread(target=self.measure, args=(req["token"],), daemon=False)
            self.job.start()
        if (req.get("op") == "command" and req.get("id") == "recheck-tools"
                and report == {"status": "applied"}):
            # The serialized gateway commits the SDK receipt before starting
            # a single bounded probe. No view or notice starts another one.
            self.tool_phase, self.tool_pending = "checking", Future()
            try:
                threading.Thread(target=_inspect_tools, args=(self.tool_check, self.tool_pending),
                                 daemon=True).start()
            except (OSError, RuntimeError):
                self.tool_pending.set_result(None)
        return report

    def invoke(self, token, method, event):
        require(token == self.activation, "inactive")
        if method == "outcome":
            # A committed request answers admission only. It never schedules a second job.
            saved = self.row("SELECT 1 FROM whitewh_console WHERE generation=? AND request=?",
                             self.generation, event["request"])
            return dict(status="applied" if saved else "absent")
        require(self.active(token), "inactive")
        if method == "view":
            return self.view(event["surface"])
        require(method == "command" and event["surface"] == "page", "unsupported")
        key = event["id"]
        if key == "start":
            return self.submit(event["request"])
        if key == "recheck-tools":
            require(self.current_page == "tools" and self.tools and self.tool_pending is None, "unsupported")
            report = self.tools.current(self.owner)
            if report is None:
                return dict(status="stale")
            try:
                self.tool_check = console_gate.tools.prepare_recheck(self.tools.recipe, report, root=self.owner.root)
            except console_gate._ERRORS:
                return dict(status="stale")
            self.page = 0
            return dict(status="applied")
        if key in ("home", "history", "usage", "review", "tools"):
            self.current_page, self.page = key, 0
        else:
            require(key in ("previous", "next"), "unsupported")
            self.page += 1 if key == "next" else -1
        return dict(status="applied")

    def view(self, surface):
        home = _action("home", "Back to operator")
        if surface == "tab":
            return dict(title="WhiteWh operator", revision=1, actions=[],
                        rows=[_row("Team controls", "Open the operator page to review builds and usage.")])
        if self.current_page == "history":
            rows, more = console_history.rows(self.owner.root, self.page)
            title, actions = "Build history", [home]
        elif self.current_page == "tools":
            report = self.tool_report()
            rows, more = _tool_rows(report, self.page, self.tool_phase)
            title, actions = "Build tools", [home]
            if report and self.tool_pending is None:
                actions.append(_action("recheck-tools", "Recheck tools"))
        elif self.current_page == "usage":
            members = self.snapshot["members"]
            more = len(members) > 10 * (self.page + 1)
            rows = [_row("Captured UTC", time.strftime("%Y-%m-%d %H:%M", time.gmtime(self.snapshot["captured"]))),
                    _row("Counts", "Whole conversations at capture time. Shared totals are omitted.")]
            for index in range(self.page * 10, min(len(members), (self.page + 1) * 10)):
                member = members[index]
                total = member["counts"].get("total")
                amount = f"{total:,} tokens" if total is not None else "No total"
                rows.append(_row(f"Slot {index + 1}", ", ".join((
                    amount, usage.COVERAGE[member["coverage"]], usage.ACTIVITY[member["activity"]]))))
            title, actions = "Session usage", [home]
        elif self.current_page == "review":
            title, rows, actions = self.review()
            more = False
        else:
            title, more = "WhiteWh operator", False
            rows = [_row("Team", "Open whitewh.teams to edit the plan and work with the team."),
                    _row("Remaining session operations", self.row("SELECT budget FROM installation")[0])]
            actions = [_action("history", "Build history")]
            if self.tools:
                report = self.tool_report()
                rows.append(_row("Local build tools", _tool_summary(report, self.tool_phase)))
                if report:
                    rows.append(_row("Recipe SHA-256", report["recipeSha256"]))
                    actions.insert(0, _action("tools", "Build tools"))
            if self.snapshot:
                actions.append(_action("usage", "Session usage"))
            if self.proposal:
                action = "build" if self.proposal["kind"] == "build" else "local Git update"
                actions.insert(0, _action("review", "Review " + action))
            else:
                rows.append(_row("Build and Git", "No operation proposed. Prepare one in the source kit."))
        if self.page:
            actions.append(_action("previous", "Previous page"))
        if more:
            actions.append(_action("next", "Next page"))
        return dict(revision=self.page + 1, title=title, rows=rows, actions=actions)

    def review(self):
        plan = self.proposal
        ready = plan["kind"] == "build"
        title = "Measure build" if ready else "Update local Git branch"
        actions = [_action("home", "Back to operator")]
        approval = plan["scopeSha256"]
        prior = self.row("SELECT result FROM whitewh_console WHERE generation=? AND approval=?",
                         self.generation, approval)
        if prior:
            state = prior[0] or ("Running" if self.job and self.job.is_alive()
                                 else "Outcome unknown. Check the original receipt.")
        elif time.time() >= self.gate.until:
            state = "Expired"
        else:
            state = "Check the reviewed scope before starting."
            actions.insert(0, _action("start", "Start build" if ready else "Update local branch"))
        return title, [*plan["rows"], _row("Status", state)], actions

    def submit(self, token):
        # Record the operator decision before starting a worker. No other request,
        # socket or process can invoke that approval again, including after a crash.
        proposal = self.proposal
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            now = time.time()
            row = self.row("SELECT state,expires FROM installation WHERE generation=?", self.generation)
            pending = self.row("""SELECT expires FROM view_tickets WHERE token=? AND activation=?
                                  AND surface='page' AND selection IS NULL AND status='unknown'""",
                               token, self.activation)
            if ((self.stop is not None and self.stop.is_set()) or not row or row[0] != "active" or not pending
                    or now >= min(row[1], self.gate.until, pending[0])
                    or self.owner.unsettled() or control.session_update.pending(self.owner)):
                return dict(status="refused")
            accepted = self.db.execute("""INSERT INTO whitewh_console VALUES(?,?,?,?,?,NULL)
                ON CONFLICT(generation, approval) DO NOTHING""",
                (self.generation, proposal["scopeSha256"], token, int(now), proposal["kind"]))
            if not accepted.rowcount:
                return dict(status="refused")
        return dict(status="applied")

    def measure(self, token):
        # The CLI supplied the proposal. No desktop field selects an executable,
        # receipt, revision, path, branch or policy. Gate rechecks all of them.
        try:
            approval = self.proposal["scopeSha256"]
            result = self.gate.run(approval)
            if (result["scopeSha256"] != approval or result["kind"] != self.proposal["kind"]
                    or (result["kind"], result["status"], result["result"]) not in {
                        ("build", "applied", "pass"), ("build", "applied", "fail"),
                        ("land", "applied", "confirmed"), ("land", "applied", "cancelled"),
                        ("land", "held", "held")}):
                return
            with closing(control.session_host._open(self.gate.operator)) as db, db:
                db.execute("""UPDATE whitewh_console SET result=? WHERE generation=? AND approval=?
                    AND request=? AND result IS NULL""", (result["result"], self.generation, approval, token))
        except Exception:
            # Even a failed reply can follow an irreversible local ref update.
            return


def panel_endpoint(value):
    """The picker and console agree on one socket inside an existing private directory."""
    try:
        directory = control.canonical(value)
        info = directory.lstat()
    except (OSError, RuntimeError, ValueError, control.Refused):
        raise control.Refused("private_panel_required") from None
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid()
            and stat.S_IMODE(info.st_mode) == 0o700, "private_panel_required")
    path = directory / "views.sock"
    # Linux pathname sockets need a terminating NUL in sun_path[108].
    require(len(os.fsencode(path)) < 108, "panel_path_too_long")
    try:
        existing = path.lstat()
    except FileNotFoundError:
        pass
    else:
        # Only the gateway can recover its own recorded interrupted socket.
        require(stat.S_ISSOCK(existing.st_mode) and existing.st_uid == os.geteuid(), "occupied_panel_socket")
    return path, info


def parse(argv):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("action", choices=("serve", "review"))
    parser.add_argument("--operator", required=True)
    parser.add_argument("--generation", required=True)
    endpoint = parser.add_mutually_exclusive_group()
    endpoint.add_argument("--panel", action="append", metavar="DIR",
                          help="Serve views.sock in an existing private directory (mode 0700) for Connect local console")
    endpoint.add_argument("--socket", metavar="PATH", help="Serve a custom display socket path (advanced)")
    parser.add_argument("--usage", action="store_true")
    parser.add_argument("--tools", nargs=2, action="append", metavar=("RECIPE", "SHA256"),
                        help="Check and recheck local prerequisites for the current Build without proposing a run")
    parser.add_argument("--expect")
    parser.add_argument("--until", type=int)
    for option in ("repo", "recipe", "build-file", "land-check"):
        parser.add_argument("--" + option, type=Path)
    for option in ("branch", "head", "base"):
        parser.add_argument("--" + option)
    for option in ("fresh", "full"):
        parser.add_argument("--" + option, action="store_true")
    return parser.parse_args(argv)


def proposed_gate(args, root):
    fields = {key: getattr(args, key) for key in ("repo", "head", "until", "recipe", "base",
              "full", "fresh", "branch", "build_file", "land_check")}
    if not any(v is not None and v is not False for v in fields.values()):
        return None
    require(args.until and args.repo and args.head and args.build_file, "incomplete_scope")
    return console_gate.Gate(root, **fields)


def execute(args, *, window=None):
    require(sys.platform == "linux", "linux_required")
    root = control.canonical(args.operator)
    control.private(root.parent)
    control.operator_database(root)
    gate = proposed_gate(args, root)
    tools = None
    if args.tools:
        require(len(args.tools) == 1 and args.action == "serve" and args.expect is None
                and gate is None, "separate_tool_check")
        recipe, digest = args.tools[0]
        tools = (control.canonical(recipe), digest)
    if args.action == "review":
        require(gate and args.panel is None and args.socket is None and not args.usage and not args.expect,
                "invalid_review")
        candidate = gate.review()
        require(candidate["generation"] == args.generation, "different_installation")
        print(json.dumps(candidate, sort_keys=True))
        return
    if args.panel:
        require(len(args.panel) == 1, "one_panel_required")
        path, directory_info = panel_endpoint(args.panel[0])
    else:
        require(args.socket, "missing_socket")
        path = Path(args.socket)
        require(path.is_absolute() and str(path) == args.socket
                and path.parent.resolve(strict=True) == path.parent, "private_socket_required")
    require(root not in path.parents, "private_socket_required")
    control.private(path.parent)
    control.outside_checkout(path)
    with closing(control.session_host._open(root)) as db:
        targets, = db.execute("SELECT targets FROM installation WHERE generation=?",
                              (args.generation,)).fetchone()
        for _, target in json.loads(targets)[1]:
            if target.get("alias") is None:
                folder = Path(target["slots"][0]["folder"])
                require(folder not in path.parents, "socket_in_worker_folder")
                require(not tools or folder not in tools[0].parents, "recipe_in_worker_folder")
    snapshot = usage.collect(root, args.generation) if args.usage else None
    with closing(control.OperatorHost(root, cli="/usr/bin/false")) as owner:
        console = Console(owner, args.generation, gate=gate, expected=args.expect, snapshot=snapshot, tools=tools,
                          stop=window.stop if window is not None else None)
        if args.panel:
            # Usage collection or proposal review may have taken time.
            _, current = panel_endpoint(args.panel[0])
            require(os.path.samestat(directory_info, current), "changed_panel")
            control.outside_checkout(path)
        with gateway.serve_at(path) as server:
            server.settimeout(1)
            if window is not None:
                # The launcher's private thread owns this loop. No socket
                # operation can author a proposal or change its approval.
                return window.serve(server, console)
            print('{"status":"ready"}', flush=True)
            while console.active(console.activation):
                try:
                    connection, _ = server.accept()
                except TimeoutError:
                    continue
                gateway.respond(connection, console)


def installed(argv):
    parser = argparse.ArgumentParser(description="Review one tool action for a desktop team.", allow_abbrev=False)
    parser.add_argument("action", choices=("attach", "build", "command", "land", "status", "recover", "cancel"))
    parser.add_argument("--registry", required=True, type=Path)
    parser.add_argument("--program", required=True, help="Reviewed provider SHA-256 from Settings")
    parser.add_argument("--desktop-key", help="The same team key used with configure.py. Omit for whitewh.teams.")
    parser.add_argument("--expect", help="Apply the proposal with this exact scope SHA-256")
    parser.add_argument("--recheck", action="store_true",
                        help="Build only. Retest quarantined suites in a full fresh run without retries.")
    for field in ("repo", "recipe", "policy"):
        parser.add_argument("--" + field, type=Path)
    parser.add_argument("--head")
    parser.add_argument("--base", help="Linux Build only. Select suites by changes since this full ancestor commit ID.")
    parser.add_argument("--branch")
    parser.add_argument("--merge-from", dest="feature", help="Exact second parent for a measured two-parent Land")
    parser.add_argument("--stage", choices=("build", "command", "land"))
    parser.add_argument("--task", type=int)
    parser.add_argument("--attempt", type=int)
    return console_gate.installed(parser.parse_args(argv))


def main(argv=None):
    os.umask(0o077)
    try:
        args = sys.argv[1:] if argv is None else argv
        if args[:1] == ["installed"]:
            print(json.dumps(installed(args[1:]), sort_keys=True))
        else:
            execute(parse(args))
    except KeyboardInterrupt:
        return 0
    except Exception as error:
        # Never disclose ticket contents, paths or tool diagnostics.
        code = str(error) if isinstance(error, control.Refused) else "unavailable"
        if isinstance(error, console_gate.ReviewError) and str(error) in {
            "need_rebased_candidate", "wrong_merge_parents", "unverified_merge_tree",
            "not_direct_child", "need_divergent_tips", "path_conflict", "possible_rename",
            "no_feature_change", "wrong_repository_or_tip", "branch_checked_out",
            "need_full_committed_run", "invalid_base", "choose_full", "unmapped_change_choose_full",
        }:
            code = str(error)
        print(json.dumps(dict(error=code)), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
