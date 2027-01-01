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
    import usage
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


def confirm(window, title, message, action, details="", *, danger=False, expand=True):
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
        area = Gtk.TextView(editable=False, cursor_visible=False, monospace=True,
                            wrap_mode=Gtk.WrapMode.WORD_CHAR, left_margin=10, right_margin=10, top_margin=8)
        area.get_buffer().set_text(details)
        scroll = Gtk.ScrolledWindow(min_content_height=270, vexpand=True)
        scroll.add(area)
        if expand:
            body.pack_start(scroll, True, True, 0)
        else:
            disclosure = Gtk.Expander(label="All settings and fingerprints")
            disclosure.add(scroll)
            body.pack_start(disclosure, True, True, 0)
    dialog.get_content_area().pack_start(body, True, True, 0)
    dialog.show_all()
    try:
        return dialog.run() == Gtk.ResponseType.OK
    finally:
        dialog.destroy()


def failure(error):
    code = str(error) if isinstance(error, control.Refused) else ""
    if not re.fullmatch("[a-z_]{1,60}", code):
        code = "unavailable"
    return f"Check the original status before continuing ({code.replace('_', ' ')})."


def expiry(timestamp):
    return time.strftime("%Y-%m-%d %H:%M:%S %Z", time.localtime(timestamp))


def describe(review):
    scope = review["scope"]
    plan = scope["review"]
    slot = plan["targets"][0]["slots"][0]
    return (f"{len(plan['targets'])} new {slot['agent'].title()} sessions with account defaults\n"
            f"Up to {plan['limit']} starts and messages until {expiry(plan['expires'])}\n\n"
            f"Project folder    {slot['folder']}\nProgram    {scope['program']}\nZerus    {scope['cli']}")


class Window(Gtk.Window):
    def __init__(self):
        super().__init__(title="WhiteWh Teams")
        self.get_style_context().add_class("launcher")
        self.set_default_size(780, 710)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.connect("delete-event", self.closing)
        self.connect("destroy", lambda *_: Gtk.main_quit())
        self.panel = self.scheduler = self.team = None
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

    def screen(self, title, intro, *parts):
        for widget in self.body.get_children():
            widget.destroy()
        for item in (label(title, "title"), label(intro, "small"), *parts):
            self.body.pack_start(item, False, False, 0)
        self.message.set_text("")
        self.body.show_all()
        self.scroll.get_vadjustment().set_value(0)

    def closing(self, *_):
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
                    stack(label("New local team"), label("Start with four slots or choose a reviewed program "
                          "from New team. You decide the folder, time and session budget before installation.", "small"),
                          button("Set up a team", self.setup, "primary"), style="box"),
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
                                      "Open team", json.dumps(review, indent=2), expand=False):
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

    def setup(self):
        folder, project = field(self, "Shared project folder", hint="An existing folder for all sessions")
        program, source = field(self, "Team program  /  optional", kind="file", hint="Default team with four slots")
        cli, executable = field(self, "Trusted Zerus executable", str(Path.home() / ".local/bin/hgs"), kind="file")
        home, workspace = field(self, "New private folder", str(Path.home() / ("WhiteWh-" + uuid.uuid4().hex[:8])),
                                kind="text")
        agent = Gtk.ComboBoxText()
        for name in ("Codex", "Claude"):
            agent.append_text(name)
        agent.set_active(0)
        duration = Gtk.SpinButton.new_with_range(1, 1440, 5)
        duration.set_value(45)
        budget = Gtk.SpinButton.new_with_range(1, 128, 1)
        budget.set_value(32)

        def preview():
            self.home = Path(home.get_text())
            custom = program.get_text()
            args = (self.home, Path(folder.get_text()), Path(cli.get_text()), agent.get_active_text().lower(),
                    duration.get_value_as_int(), budget.get_value_as_int())
            if not confirm(self, "Check this Zerus installation?",
                           "This runs the selected executable to check support and read the computer ID. "
                           "It prepares a private configuration. No session will start.",
                           "Prepare review", f"Executable  {args[2]}\nProject  {args[1]}\nPrivate folder  {self.home}"):
                return

            def prepare():
                return launch_team.prepare(*args, program=Path(custom) if custom else None)

            self.work("Checking support and preparing settings…",
                      lambda: launch_runtime.new_home(*args[:3], prepare), self.review)

        self.screen("New local team", "Use a fresh private folder outside the project. Keep the same installed "
                    "CLI until you revoke access.", project, workspace, executable, source,
                    stack(stack(label("New sessions", "small"), agent),
                          stack(label("Minutes", "small"), duration), stack(label("Starts and sends", "small"), budget),
                          horizontal=True),
                    stack(button("Back", self.start), button("Review access…", preview, "primary"), horizontal=True))

    def review(self, review):
        if confirm(self, "Allow this team to use Zerus?",
                   describe(review) + "\n\nThe scheduler can act within these limits "
                   "without another prompt. Installation alone starts no work.", "Allow and install",
                   json.dumps(review, indent=2, ensure_ascii=True), expand=False):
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
                stack(run, button("Review phone report…", self.snapshot), horizontal=True), style="box"))
        if not active and (self.panel or self.scheduler):
            if self.panel:
                actions.append(button("Close panel", self.stop_panel))
            if self.scheduler:
                actions.append(button("Stop scheduling", self.stop_schedule))
        if not self.panel and not self.scheduler:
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
                                "Continue the original approval. No additional sessions will be authorized.",
                                "Resume", json.dumps(review, indent=2))):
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
            self.work("Closing the grant…", lambda: launch_runtime.revoke(self.home, self.generation),
                      self.show_team, lambda: self.show_team(self.team))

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

        self.screen("Prepare local Git update" if land else "Prepare build",
                    "Use the checkout and recipe you inspected. An expired proposal cannot start work. "
                    "The review will keep a private copy of the current gate reference.",
                    folder, commit, second, third,
                    stack(label("Valid for up to this many minutes", "small"), minutes, horizontal=True),
                    stack(button("Back", back), button("Review proposal…", preview, "primary"), horizontal=True))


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
