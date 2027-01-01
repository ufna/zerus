#!/usr/bin/python3 -IB
"""Graphical front door to a private Linux source team. Run from a verified kit."""

import json
import os
from pathlib import Path
import re
import sys
import threading
import time
import uuid

import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk, Pango

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import launch_gate
    import launch_team
    import launch_runtime
    import phone_status
    import usage
    import whitewh
finally:
    sys.path.pop(0)


CSS = b"""
.launcher {background:#121820; color:#f1f5fc;}
.launcher label { color:#e4e9f4; font-size: 15px; }
.launcher .title { color:#fff; font-size:25px; font-weight:700; }
.launcher .small { color:#aebfd2; font-size:14px; }
.launcher .accent { color:#76dfcc; font-weight:700; font-size:14px; }
.launcher button, .launcher combobox button { background:#253243; border:1px solid #405065;
  border-radius:8px; padding:7px 12px; box-shadow:none; text-shadow:none; }
.launcher button:hover { background:#354762; }
.launcher button.primary { background:#73ddc6; border-color:#73ddc6; }
.launcher button.primary:hover { background:#9cead9; }
.launcher button.primary label { color:#0a2b29; font-weight:700; }
.launcher button.danger label { color:#ffb0ac; }
.launcher button:disabled { opacity:0.55; }
.launcher entry, .launcher spinbutton, .launcher textview text {
  background:#10151c; color:#f4f6fb; border-color:#39475a; font-size:14px; }
.launcher entry { padding:4px 10px; }
.launcher .box {background:#1b2532; border-radius:12px; padding:17px;}
.launcher selection {background:#365c80; color:white;}
"""


def label(text, style=None, *, selectable=False):
    item = Gtk.Label(label=text, xalign=0, selectable=selectable)
    item.set_line_wrap(True)
    item.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
    item.set_max_width_chars(74)
    if style:
        item.get_style_context().add_class(style)
    return item


def stack(*children, horizontal=False, style=None):
    item = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL if horizontal else Gtk.Orientation.VERTICAL, spacing=12)
    if style:
        item.get_style_context().add_class(style)
    for child in children:
        item.pack_start(child, False, False, 0)
    return item


def button(text, cb, style=None):
    item = Gtk.Button(label=text)
    item.connect("clicked", lambda _: cb())
    if style:
        item.get_style_context().add_class(style)
    return item


def choose(window, title, *, folder=True):
    mode = Gtk.FileChooserAction.SELECT_FOLDER if folder else Gtk.FileChooserAction.OPEN
    picker = Gtk.FileChooserDialog(title=title, transient_for=window, action=mode, modal=True)
    picker.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Select", Gtk.ResponseType.OK)
    try:
        if picker.run() == Gtk.ResponseType.OK:
            return picker.get_filename()
    finally:
        picker.destroy()


def field(window, title, value="", *, kind="folder", hint=""):
    entry = Gtk.Entry(text=value, placeholder_text=hint, hexpand=True)
    row = Gtk.Box(spacing=8)
    row.pack_start(entry, True, True, 0)

    def select():
        path = choose(window, title, folder=kind == "folder")
        if path:
            entry.set_text(path)

    if kind != "text":
        row.add(button("Browse…", select))
    return entry, stack(label(title, "small"), row)


def reader(text, height):
    area = Gtk.TextView(editable=False, cursor_visible=False, monospace=True,
                        wrap_mode=Gtk.WrapMode.WORD_CHAR, left_margin=10, right_margin=10, top_margin=8)
    area.get_buffer().set_text(text)
    scroll = Gtk.ScrolledWindow(min_content_height=height, vexpand=True)
    scroll.set_overlay_scrolling(False)
    scroll.add(area)
    return scroll


def confirm(window, title, message, action, details="", *, danger=False):
    dialog = Gtk.Dialog(title=title, transient_for=window, modal=True, destroy_with_parent=True)
    dialog.set_default_size(654, -1)
    dialog.get_style_context().add_class("launcher")
    dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
    yes = dialog.add_button(action, Gtk.ResponseType.OK)
    yes.get_style_context().add_class("danger" if danger else "primary")
    dialog.set_default_response(Gtk.ResponseType.CANCEL)
    body = stack(label(title, "title"), label(message, selectable=True))
    body.set_border_width(20)
    if details:
        body.pack_start(reader(details, 270), True, True, 0)
    dialog.get_content_area().pack_start(body, True, True, 0)
    dialog.show_all()
    try:
        return dialog.run() == Gtk.ResponseType.OK
    finally:
        dialog.destroy()


def failure(error):
    code = str(error) if isinstance(error, control.Refused) else ""
    field = re.fullmatch(r"invalid_plan_field ([a-z0-9 .+]{1,32})", code)
    if field:
        return f"Check {field[1]} in the team plan and open the corrected file again."
    if code == "invalid_plan_json":
        return "Choose a whitewh.team/1 plan in UTF-8 JSON with no duplicate keys."
    if code == "unreadable_plan":
        return "Choose a regular team plan file up to 64 KiB. Use its real path without links."
    if code == "changed_plan":
        return "The selected plan changed. Open the file again to review the new draft."
    if code == "plan_over_budget":
        return "Choose enough starts and sends for one pass, or split the plan into smaller teams."
    if code == "different_operation_limit":
        return "Choose the limit used to generate this team program. The default program supports up to 128."
    if code == "owner_settings_unsupported":
        return "Check that this Zerus installation supports the slot count and any review notes you selected."
    if code == "different_cli":
        return "The selected executable must match the exact hgs path in the configuration."
    if code == "wrong_target_count":
        return "The slot count must match the selected team program. The default program uses four."
    if not re.fullmatch("[a-z_]{1,60}", code):
        code = "unavailable"
    return f"Check the original status before continuing ({code.replace('_', ' ')})."


def expiry(timestamp):
    return time.strftime("%Y-%m-%d %H:%M:%S %Z", time.localtime(timestamp))


def notes_picker(enabled=True):
    notes = Gtk.CheckButton(label="Allow review notes   /   1,024-byte messages and 384-byte notes")
    notes.set_active(enabled)
    return notes, stack(notes, label("A worker can receive a checker's notes on a retry. "
                                    "Keep secrets out of notes and treat them as untrusted text.", "small"))


def amount(count, noun):
    return f"{count} {noun}" + ("" if count == 1 else "s")


def cost(draft, limit=None):
    estimate = draft["onePass"]
    total = estimate["operations"]
    line = (f"One pass needs {total} operations "
            f"({amount(estimate['starts'], 'start')} and {amount(estimate['sends'], 'send')}).")
    if total > control.MAX_OPERATIONS:
        return line + " Split the plan to fit the 1,024-operation limit."
    if draft["overBudget"] and (limit is None or total > limit):
        return line + f" Select at least {total} starts and sends in setup."
    if limit is not None and total > limit:
        return line + " The selected limit will stop the queue early."
    return line + " Allow extra for retries."


def plan_details(draft, *, preview=False):
    """Describe the original draft with the same initial routes as the trusted provider."""
    plan = draft["plan"]
    members = plan["members"]
    gates = {"decide": "Owner decision", "owner": "Owner build decision", "build": "Build (measured)"}
    lines = [] if preview else [plan["name"], plan["goal"], ""]
    number = 0
    for i, phase in enumerate(plan["phases"], 1):
        extra = ""
        if i > 1:
            extra += "   /   Waits for earlier phases" if phase["barrier"] else "   /   Can overlap"
        if i == len(plan["phases"]) and plan.get("intake") == "free":
            extra += "   /   Free intake"
        lines += [f"Phase {i}   /   {phase['name']}{extra}"]
        for task in phase["tasks"]:
            number += 1
            pipeline = task["pipeline"]
            steps = []
            for kind in ("work", *whitewh.CATALOG[pipeline]):
                slot = whitewh.executor(dict(task, routes=[0, 0, 0]), kind, len(members))
                steps.append(f"{kind.title()} {slot} ({members[slot - 1]})" if slot else gates.get(kind, kind.title()))
            if pipeline == "none":
                steps.append("Accept on worker pass")
            lines += ["", f"#{number}   {task['text']}", "Criteria   " + (task["criteria"] or "None supplied")]
            if "details" in task:
                lines.append("Details   " + task["details"])
            needs = ", ".join(f"#{n}" for n in task["deps"]) or "None"
            lines += [f"{task['minutes']} min   /   Depends on   {needs}", f"{pipeline}   /   " + " → ".join(steps)]
        lines.append("")
    lines.append("Member slots")
    lines.extend(f"{i}   {name}" for i, name in enumerate(members, 1))
    lines += ["", f"Messages up to {draft['maxTextBytes']} bytes",
              f"Review notes up to {draft['resultTextBytes']} bytes" if draft["resultTextBytes"] else "Numeric replies",
              "File   " + draft["source"], "JSON SHA-256   " + draft["fileSha256"],
              "Program SHA-256   " + draft["sha256"]]
    if preview:
        lines.append("Choosing more than 128 starts and sends changes the program digest. Check it at approval.")
    return "\n".join(lines)


def describe(review):
    scope = review["scope"]
    plan = scope["review"]
    targets = plan["targets"]
    attached = sum("existing" in target["slots"][0] for target in targets)
    remote = sum(bool(target.get("alias")) for target in targets)
    owners = len({target["machine"] for target in targets})
    summary = (f"New sessions   {len(targets) - attached}     Existing sessions   {attached}\n"
               f"Computers   {owners}     Remote slots via SSH   {remote}\n"
               f"Up to {plan['limit']} starts, attachments and sends until {expiry(plan['expires'])}")
    if "per_hour" in plan:
        summary += f"\nHourly limit per computer   {plan['per_hour']}"
    if scope.get("resultTextBytes"):
        summary += f"\nMessages up to 1,024 bytes. Results may include up to {scope['resultTextBytes']} bytes of text."
    if "draft" in review:
        summary += "\n" + cost(review["draft"], plan["limit"])
    return summary


def details(review):
    """Keep the original complete public scope visible, including every slot and pin."""
    scope = review["scope"]
    lines = [f"Zerus    {scope['cli']}", f"Program    {scope['program']}", f"Operator    {scope['operator']}"]
    for i, target in enumerate(scope["review"]["targets"], 1):
        slot = target["slots"][0]
        action = "Attach" if "existing" in slot else "Start"
        route = "SSH " + target["alias"] if target.get("alias") else "Local"
        name = "    " + review["draft"]["plan"]["members"][i - 1] if "draft" in review else ""
        lines += ["", f"Slot {i}    {action} {slot['agent'].title()}    {route}{name}",
                  f"Folder    {slot['folder']}"]
        if "existing" in slot:
            lines.append("Session    " + slot["existing"]["name"])
        for key in ("account", "model", "effort"):
            if key in slot:
                lines.append(key.title() + "    " + slot[key])
    if "draft" in review:
        lines += ["", "Original draft at installation", plan_details(review["draft"])]
    approval = dict(scope=scope, scopeSha256=review["scopeSha256"])
    lines += ["", "Complete approval", json.dumps(approval, indent=2, ensure_ascii=True)]
    return "\n".join(lines)


def setup_paths(window):
    cli, executable = field(window, "Trusted Zerus executable", str(Path.home() / ".local/bin/hgs"), kind="file")
    home, workspace = field(window, "New private folder", str(Path.home() / ("WhiteWh-" + uuid.uuid4().hex[:8])),
                            kind="text")
    return cli, executable, home, workspace


def agent_picker(members=None):
    choice = Gtk.ComboBoxText()
    choice.append("codex", "Codex")
    choice.append("claude", "Claude")
    choice.append("mixed", "Choose by slot")
    choice.set_active(0)
    count = Gtk.SpinButton.new_with_range(3, 16, 1)
    count.set_value(len(members) if members else 4)
    slots = []
    grid = Gtk.Grid(column_spacing=10, row_spacing=8)
    for i in range(len(members) if members else 16):
        item = Gtk.ComboBoxText()
        item.append("codex", f"{i + 1}   Codex")
        item.append("claude", f"{i + 1}   Claude")
        item.set_active(0)
        cell = item
        if members:
            name = label(members[i], "small")
            name.set_max_width_chars(15)
            cell = stack(name, item)
        grid.attach(cell, i % 4, i // 4, 1, 1)
        slots.append(item)
    group = Gtk.Revealer()
    group.add(grid if members else stack(
        stack(label("Slots in program order", "small"), count, horizontal=True),
        label("Use four for the default program. Match the size and order of a custom team.", "small"), grid))

    def update(*_):
        group.set_reveal_child(choice.get_active_id() == "mixed")
        for i, slot in enumerate(slots):
            visible = i < count.get_value_as_int()
            slot.set_no_show_all(not visible)
            slot.set_visible(visible)

    def read():
        if choice.get_active_id() == "mixed":
            return tuple(slot.get_active_id() for slot in slots[:count.get_value_as_int()])
        return choice.get_active_id()

    choice.connect("changed", update)
    count.connect("value-changed", update)
    update()
    return choice, group, read


class Window(Gtk.Window):
    def __init__(self):
        super().__init__(title="WhiteWh Teams")
        self.get_style_context().add_class("launcher")
        self.set_default_size(780, 710)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.connect("delete-event", self.closing)
        self.connect("destroy", lambda *_: Gtk.main_quit())
        self.panel = self.scheduler = self.team = self.phone = None
        self.phone_ready = False
        self.busy = self.editing = False
        self.body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=16)
        self.message = label("", "accent", selectable=True)
        self.scroll = Gtk.ScrolledWindow(vexpand=True)
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.add(self.body)
        shell = stack(label("WHITEWH   /   TEAMS", "accent"))
        shell.set_border_width(23)
        shell.pack_start(self.scroll, True, True, 0)
        shell.pack_start(self.message, False, False, 0)
        self.add(shell)
        self.start()

    def screen(self, title, intro, *parts, spacing=16):
        for widget in self.body.get_children():
            widget.destroy()
        self.body.set_spacing(spacing)
        for item in (label(title, "title"), label(intro, "small"), *parts):
            self.body.pack_start(item, False, False, 0)
        self.message.set_text("")
        self.body.show_all()
        self.scroll.get_vadjustment().set_value(0)

    def closing(self, *_):
        if self.phone:
            self.phone.stop.set()
            self.message.set_text("Stopping the status file. Close the window once updates have stopped.")
            return True
        if self.busy or self.panel or self.scheduler:
            self.message.set_text("Wait for pending actions, stop scheduling and close the panel first.")
            return True
        return False

    def work(self, text, task, done, failed=None):
        if self.busy:
            return
        self.busy = True
        self.message.set_text(text)
        self.body.set_sensitive(False)

        def finish(result, error):
            self.busy = False
            self.body.set_sensitive(True)
            if error:
                if failed:
                    failed()
                self.message.set_text(error)
            else:
                self.message.set_text("")
                done(result)

        def run():
            try:
                result = task()
            except Exception as error:
                GLib.idle_add(finish, None, failure(error))
            else:
                GLib.idle_add(finish, result, None)
        threading.Thread(target=run).start()

    def start(self):
        self.home = self.team = None
        self.screen("Open a team",
                    "Give a team a private workspace for its settings. Keep the project files separate.",
                    stack(label("New local team"), label("Open the JSON from new-team.html or a Lead. "
                          "You can also set up an empty team or use a reviewed program.", "small"),
                          stack(button("Open team plan…", self.open_plan, "primary"),
                                button("Set up a team", self.setup), horizontal=True), style="box"),
                    stack(label("Prepared configuration"), label("Use a private control.py configuration for "
                          "different folders, account settings, existing sessions or remote computers.", "small"),
                          button("Import configuration…", self.import_config), style="box"),
                    stack(label("Existing team"), label("Choose the private folder that contains operator and panel. "
                          "You can also reopen an unfinished review.", "small"),
                          button("Open private folder…", self.open_existing), style="box"),
                    label("Use only a kit and Zerus installation you trust. Agents keep their usual computer "
                          "access. A working folder does not restrict what they can read or change.", "small"))

    def open_existing(self):
        name = choose(self, "Open private team folder")
        if name:
            self.home = Path(name)
            self.reopen()

    def reopen(self):
        def verify():
            saved = launch_team.status(self.home)
            review = None
            if saved["status"] == "active":
                review = launch_team.verify_active(self.home, saved["generation"])
            elif saved["status"] == "enrolling":
                review = launch_team.review(self.home)
                control.require(review["scopeSha256"] == saved["scopeSha256"], "different_proposal")
            return saved, review

        def opened(pair):
            saved, review = pair
            if review and not confirm(self, "Open this approved team?",
                                      describe(review) + "\n\nOpening the team does not start the queue.",
                                      "Open team", details(review)):
                self.start()
                return
            self.show_team(saved)

        if os.path.lexists(self.home / "operator"):
            self.work("Checking the original installation…", verify, opened, self.recovery)
        else:
            self.work("Reading local scope…", lambda: launch_team.review(self.home), self.review)

    def recovery(self):
        self.screen("Check this installation", "Keep this folder. Check the original status before making "
                    "any new request. If the CLI, configuration or project moved, use the recovery instructions "
                    "in launcher.md. You can suspend access on the owning computer.",
                    label(str(self.home), selectable=True),
                    stack(button("Back", self.start), button("Reopen and check", self.reopen, "primary"),
                          horizontal=True))

    def import_config(self):
        source, config = field(self, "Prepared control.py configuration", kind="file",
                               hint="Select a private JSON file")
        cli, executable, home, workspace = setup_paths(self)

        def preview():
            path, selected = Path(source.get_text()), Path(cli.get_text())
            self.home = Path(home.get_text())

            def prepare():
                return launch_team.import_config(self.home, path, selected)

            self.work("Checking the configuration and preparing the review…",
                      lambda: launch_runtime.new_home(self.home, path, selected, prepare), self.review)

        self.screen("Import a configuration",
                    "Prepare a new installation from a private file. To continue an existing installation, "
                    "open its original private folder instead.", config, executable, workspace,
                    label("Choose the trusted hgs file independently. Its path must match the configuration. "
                          "Review saves a private copy without running hgs or contacting any computer. "
                          "Check every remote alias, host key and machine ID independently.", "small"),
                    stack(button("Back", self.start), button("Review configuration…", preview, "primary"),
                          horizontal=True))

    def open_plan(self):
        source = choose(self, "Open a team plan in JSON", folder=False)
        if source:
            self.work("Checking the team plan…",
                      lambda: launch_team.preview_plan(Path(source), findings=True), self.plan)

    def plan(self, draft):
        stats = draft["onePass"]
        counts = "   /   ".join((f"{draft['slots']} members", amount(stats["phases"], "phase"),
                                 amount(stats["tasks"], "task")))
        notes, option = notes_picker(bool(draft["resultTextBytes"]))

        def change_notes(*_):
            enabled = notes.get_active()

            def preview():
                updated = launch_team.preview_plan(Path(draft["source"]), findings=enabled)
                control.require(updated["fileSha256"] == draft["fileSha256"], "changed_plan")
                return updated

            self.work("Checking the plan and reply limits…", preview, self.plan, lambda: self.plan(draft))

        notes.connect("toggled", change_notes)
        actions = stack(button("Back", self.start), button("Choose another…", self.open_plan), horizontal=True)
        if stats["operations"] <= control.MAX_OPERATIONS:
            actions.add(button("Set up this team", lambda: self.setup(draft), "primary"))
        self.screen("Review team plan", "Check each task and who reviews it. This preview grants no access.",
                    stack(label(draft["plan"]["name"] + "   /   " + counts, "accent"),
                          label(draft["plan"]["goal"]), label(cost(draft), "small"), style="box"),
                    reader(plan_details(draft, preview=True), 240), option, actions)

    def setup(self, draft=None):
        folder, project = field(self, "Shared project folder", hint="An existing folder for all sessions")
        cli, executable, home, workspace = setup_paths(self)
        agent, roster, agents = agent_picker(draft["plan"]["members"] if draft else None)

        def reveal_slots(*_):
            if roster.get_child_revealed():
                position = self.scroll.get_vadjustment()
                position.set_value(position.get_upper() - position.get_page_size())

        roster.connect("notify::child-revealed", reveal_slots)
        duration = Gtk.SpinButton.new_with_range(1, 1440, 5)
        duration.set_value(45)
        budget = Gtk.SpinButton.new_with_range(1, control.MAX_OPERATIONS, 1)
        budget.set_value(32)
        if draft:
            estimate = label(cost(draft, 32), "small")
            budget.connect("value-changed", lambda b: estimate.set_text(cost(draft, b.get_value_as_int())))
            source = stack(label(f"{draft['plan']['name']}   /   {draft['slots']} slots", "accent"), estimate)
        else:
            program, custom_program = field(self, "Team program  /  optional", kind="file",
                                            hint="Default team with four slots")
            notes, option = notes_picker()
            program.connect("changed", lambda entry: option.set_visible(not entry.get_text()))
            source = stack(custom_program, option)

        def preview():
            self.home = Path(home.get_text())
            custom = "" if draft else program.get_text()
            findings = draft is None and not custom and notes.get_active()
            args = (self.home, Path(folder.get_text()), Path(cli.get_text()), agents(),
                    duration.get_value_as_int(), budget.get_value_as_int())
            if not confirm(self, "Check this Zerus installation?",
                           "This runs the selected executable to check support and read the computer ID. "
                           "It prepares a private configuration. No session will start.",
                           "Prepare review", f"Executable  {args[2]}\nProject  {args[1]}\nPrivate folder  {self.home}"):
                return

            def prepare():
                return launch_team.prepare(*args, program=Path(custom) if custom else None, draft=draft,
                                           findings=findings)

            self.work("Checking support and preparing settings…",
                      lambda: launch_runtime.new_home(*args[:3], prepare), self.review)

        back = (lambda: self.plan(draft)) if draft else self.start
        self.screen("New local team", "Use a fresh private folder outside the project. Keep the same installed "
                    "CLI until you revoke access.", project, workspace, executable, source,
                    stack(stack(label("New sessions", "small"), agent),
                          stack(label("Minutes", "small"), duration), stack(label("Starts and sends", "small"), budget),
                          horizontal=True),
                    roster,
                    stack(button("Back", back), button("Review access…", preview, "primary"), horizontal=True),
                    spacing=10)

    def review(self, review):
        if confirm(self, "Allow this team to use Zerus?",
                   describe(review) + "\n\nCheck all slots, identities and settings below. Installation contacts "
                   "the owners and grants access. It starts no sessions. Running the queue can start sessions "
                   "and send instructions without another prompt.",
                   "Allow and install", details(review)):
            self.work("Enrolling the approved team…", lambda: launch_team.install(self.home, review["scopeSha256"]),
                      self.show_team, self.recovery)
        else:
            home = self.home
            self.start()
            self.message.set_text(f"No grant added. Reopen this private folder to resume the review\n{home}")

    def refresh(self):
        self.work("Reading team status…", lambda: launch_team.status(self.home), self.show_team)

    def show_team(self, info):
        if self.team and self.team["generation"] != info["generation"]:
            self.stop_phone()
            self.message.set_text("The installation changed. Stop this window and review it again.")
            return
        self.team = info
        self.generation = info["generation"]
        active = info["status"] == "active" and info["expires"] > time.time()
        intro = f"Last check   /   {info['status'].capitalize()}   /   {info['remaining']} operations left   /   Ends {expiry(info['expires'])}"
        actions = [button("Refresh", self.refresh)]
        sections = []
        if info["status"] == "enrolling":
            actions.append(button("Review incomplete setup…", self.resume))
        if active:
            display = stack(button("Close panel", self.stop_panel) if self.panel
                            else button("Open panel", self.open_panel, "primary"), horizontal=True)
            if self.panel:
                display.add(button("Prepare build…", lambda: self.gate(False)))
                display.add(button("Prepare Git update…", lambda: self.gate(True)))
            sections.append(stack(label("1   Connect to Zerus"),
                label("In Settings → Extensions → Local providers, choose Connect local console and select "
                      "this folder. Leave this window open.", "small"),
                label(str(self.home / "panel"), selectable=True), display, style="box"))
            run = button("Stop scheduling", self.stop_schedule) if self.scheduler else button(
                "Run approved work", self.run_schedule, "primary")
            sections.append(stack(label("2   Run the queue"),
                label("Running until the next decision or deadline." if self.scheduler else
                      "Review the plan in Zerus first. Run again after a build or a decision. A running "
                      "queue can start agents and submit messages.", "small"),
                run, style="box"))
            phone = stack(button("Review phone report…", self.snapshot), horizontal=True)
            if self.phone:
                if self.phone_ready and not self.phone.stop.is_set():
                    phone.add(button("Copy status link", self.copy_status))
                phone.add(button("Stop updates", self.stop_phone))
            else:
                phone.add(button("Set up status file…", self.start_phone))
            sections.append(stack(label("3   Check from your phone"),
                label("Save a report once or keep a local text file up to date. Open the link again "
                      "in a Zerus conversation on this computer to read changes. No alerts are sent.",
                      "small"), phone, style="box"))
        elif self.phone:
            self.stop_phone()
        if not active and (self.panel or self.scheduler):
            if self.panel:
                actions.append(button("Close panel", self.stop_panel))
            if self.scheduler:
                actions.append(button("Stop scheduling", self.stop_schedule))
        if not self.panel and not self.scheduler and not self.phone:
            actions.append(button("Other team", self.start))
        if info["status"] in ("active", "enrolling"):
            actions.append(button("Revoke access…", self.disable, "danger"))
        self.screen("Team controls", intro, *sections, label(str(self.home), "small", selectable=True),
                    stack(*actions, horizontal=True))
        if info.get("unresolved"):
            self.message.set_text("A decision needs investigation. Check its original receipt before continuing.")

    def resume(self):
        def resume_after_review(review):
            if (review["scopeSha256"] == self.team.get("scopeSha256")
                    and confirm(self, "Resume this enrollment?",
                                describe(review) + "\n\nContinue the original approval with its saved keys.",
                                "Resume", details(review))):
                self.work("Checking enrollment…",
                          lambda: launch_team.enroll(self.home, generation=self.generation), self.show_team)
            else:
                self.message.set_text("No change made. Check the original configuration.")
        self.work("Checking the saved configuration…", lambda: launch_team.review(self.home), resume_after_review)

    def start_worker(self, key, job):
        def run():
            try:
                result = job()
                if key == "panel":
                    text = "Panel closed. The grant remains separate."
                elif key == "phone":
                    text = "Status updates stopped. Private files you saved separately are unchanged."
                else:
                    text = "Scheduling stopped. " + {
                        "gate": "Review the waiting decision in Zerus.",
                        "done": "All work is decided.",
                        "signal": "Check the latest receipts in Zerus.",
                        "draft": "Approve drafts in Zerus first.",
                    }.get(result["stop"], result["stop"].capitalize())
            except Exception as error:
                text = failure(error)
            try:
                status = launch_team.status(self.home)
            except Exception:
                status = None
            GLib.idle_add(finish, text, status)

        def finish(text, status):
            setattr(self, key, None)
            if not self.busy and not self.editing:
                self.show_team(status or self.team)
                self.message.set_text(text)

        self.editing = False
        self.show_team(self.team)
        threading.Thread(target=run).start()

    def open_panel(self):
        def ready():
            self.message.set_text("Panel ready. In Zerus connect to the panel folder shown above.")

        self.panel = launch_runtime.Panel(self.home, self.generation, lambda: GLib.idle_add(ready))
        self.start_worker("panel", self.panel.run)
        self.message.set_text("Opening a private local panel…")

    def stop_panel(self):
        if self.panel:
            self.panel.stop.set()
            self.message.set_text("Closing after any admitted action finishes…")

    def run_schedule(self):
        self.scheduler = threading.Event()
        end, home, key, stop = self.team["expires"], self.home, self.generation, self.scheduler
        self.start_worker("scheduler", lambda: launch_runtime.schedule(home, key, end, stop))

    def stop_schedule(self):
        if self.scheduler:
            self.scheduler.set()
            self.message.set_text("Finishing the current operation before stopping…")

    def disable(self):
        if confirm(self, "Revoke access?", "Close this approval permanently. Sessions and already admitted "
                   "operations may continue. Verify the final status before creating a replacement team.",
                   "Revoke access", str(self.home) + "\n" + self.generation, danger=True):
            self.stop_schedule()
            self.stop_panel()
            self.stop_phone()
            self.work("Closing the grant…", lambda: launch_runtime.revoke(self.home, self.generation),
                      self.show_team, lambda: self.show_team(self.team))

    def start_phone(self):
        if self.phone:
            return
        def ready():
            if self.phone is session and not session.stop.is_set():
                self.phone_ready = True
                if not self.editing and not self.busy:
                    self.show_team(self.team)
                    self.message.set_text("Status file ready. Copy the link to use it on this computer.")
        session = phone_status.Status(self.home, self.generation, self.team["expires"],
                                      lambda: GLib.idle_add(ready))
        if confirm(self, "Keep a private status file up to date?",
                   "Check the queue every 30 seconds until stopped or access expires. The file contains "
                   "progress and pending decisions. Anyone who can read the file can see these details. "
                   "No link is shared automatically.", "Start updates", str(session.path)):
            self.phone, self.phone_ready = session, False
            self.start_worker("phone", session.run)
            self.message.set_text("Preparing a local status file…")

    def copy_status(self):
        if self.phone and self.phone_ready and not self.phone.stop.is_set() and not self.phone.closed.is_set():
            Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(self.phone.link, -1)
            self.message.set_text("Copied. Ask a session on this computer to include the link in a reply.")

    def stop_phone(self):
        if self.phone:
            self.phone.stop.set()

    def snapshot(self):
        def save(data):
            message, html = data
            target = self.home / ("usage-" + uuid.uuid4().hex[:12] + ".html")
            if confirm(self, "Save this private report?", message + " Save one offline file in the private "
                       "folder. Nothing is sent to a phone.", "Save report", str(target)):
                self.work("Saving report…", lambda: launch_runtime.save_report(target, html),
                          lambda _: self.message.set_text(f"Saved offline report\n{target}"))
        self.work("Reading approved session summaries…", lambda: usage.phone_snapshot(
            self.home / "operator", self.generation), save)

    def gate(self, land):
        self.editing = True
        repo, folder = field(self, "Local checkout with the committed change")
        head, commit = field(self, "Commit to review", kind="text", hint="Use the current HEAD if empty")
        extra, second = field(self, "Optional Land check" if land else "Reviewed build recipe", kind="file")
        value, third = field(self, "Local target" if land else "Optional base commit", kind="text",
                             hint="refs/heads/integration" if land else "Leave empty to run every suite")
        minutes = Gtk.SpinButton.new_with_range(1, 120, 1)
        minutes.set_value(10)

        def back():
            self.editing = False
            self.show_team(self.team)

        def preview():
            if not self.panel or self.panel.closed.is_set():
                back()
                self.message.set_text("Open the panel first.")
                return
            path = Path(repo.get_text())
            options = {}
            if land:
                options.update(branch=value.get_text(), policy=Path(extra.get_text()) if extra.get_text() else None)
            else:
                options.update(recipe=Path(extra.get_text()), base=value.get_text() or None)
            until = min(self.team["expires"], int(time.time()) + minutes.get_value_as_int() * 60)
            requested = head.get_text()

            def prepare():
                oid = requested or launch_runtime.commit(path)
                return launch_gate.proposal(self.home / "operator", self.generation, path, oid, until, **options)
            self.work("Reading current evidence…", prepare, inspect)

        def inspect(result):
            argv, approval = result
            if not self.panel:
                back()
                self.message.set_text("Panel closed. Reopen it and check the proposal.")
                return
            summary = "\n".join(f"{r['label']}    {r['value']}" for r in approval["rows"])
            if confirm(self, "Offer this action in Zerus?", "This replaces the previous proposal. "
                       "The action starts only when you confirm it in the connected operator page.",
                       "Offer in Zerus", summary + "\n\n" + json.dumps(approval["scope"], indent=2)):
                panel = self.panel
                def shown(_):
                    back()
                    self.message.set_text("In the Zerus operator page, refresh and review the new proposal.")
                self.work("Checking the exact proposal…", lambda: panel.propose(argv, approval["scopeSha256"]), shown)

        checks = label("", "small", selectable=True)
        def verify():
            path = Path(extra.get_text())
            checks.set_text("")
            self.work("Checking tools without running them…",
                      lambda: launch_gate.prerequisites(self.home / "operator", path), checks.set_text)
        controls = stack(button("Back", back), horizontal=True)
        if not land:
            extra.connect("changed", lambda *_: checks.set_text(""))
            controls.add(button("Check tools", verify))
        controls.add(button("Review proposal…", preview, "primary"))
        self.screen("Prepare local Git update" if land else "Prepare build",
                    "Use the checkout and recipe you inspected. An expired proposal cannot start work. "
                    "The review will keep a private copy of the current gate reference.",
                    folder, commit, second, third,
                    stack(label("Valid for up to this many minutes", "small"), minutes, horizontal=True),
                    controls, checks)


def main():
    os.umask(0o077)
    settings = Gtk.Settings.get_default()
    settings.set_property("gtk-application-prefer-dark-theme", True)
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    window = Window()
    window.show_all()
    Gtk.main()


if __name__ == "__main__":
    main()
