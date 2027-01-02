"""New team plans are reviewed data. Starting a provider only creates drafts."""
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

import configure


PAGE = dict(surface="page", selection=None)


def task(text, **changes):
    return dict(text=text, criteria="", owner=2, pipeline="docs", minutes=30, deps=[]) | changes


def plan():
    return dict(format="whitewh.team/1", name="Field guide", goal="Prepare v2",
                members=["Lead", "Writer", "Reviewer"], phases=[
                    dict(name="Draft", barrier=True, tasks=[
                        task('[1] Literal "quotes" and {1 + 1}', criteria="Keep the author's backslash \\"),
                        task("Explain café settings", pipeline="check", minutes=1, deps=[1])]),
                    dict(name="Publish", barrier=False, tasks=[
                        task("Package examples", pipeline="release", minutes=1440, deps=[1, 2])])])


def previous(program, revision):
    """Reconstruct and verify the earlier stock program inside an exported kit."""
    stock = configure.BASE.read_bytes()

    def restore(start, stop, original=b""):
        nonlocal stock
        begin = stock.index(start)
        stock = stock[:begin] + original + stock[stock.index(stop, begin):]

    # Undo the availability and deferral fixes for the first inbox release.
    restore(b'            # Availability gates dispatch.', b'                task.pop("swap_test")',
            b'            if "swap_test" in task and not self.test_exchange(task):\n')
    stock = (stock.replace(b', *, check_availability=True', b'')
             .replace(b', check_availability=True', b'')
             .replace(b'if check_availability and slot in', b'if slot in')
             .replace(b'all(not self.issue(t, check_availability=check_availability) for t in (task, moved))',
                      b'not self.issue(task) and not self.issue(moved)')
             .replace(b'and (reason := addition_issue(p, item))', b'and not current_addition(p, item)')
             .replace(b'if addition_issue(p, item):', b'if not current_addition(p, item):'))
    restore(b'                item.update(state="deferred", reason=reason)', b'            if item["kind"] == "priority"',
            b'                item.update(state="deferred", reason="Standard phase finished or the proposed addition changed.")\n'
            b'                return\n')
    restore(b'def addition_issue(p, item):', b'def proposed_change', b'''def current_addition(p, item):
    task = item["task"]
    phase = task["phase"]
    try:
        if p.prepare(item["input"], phase_number=phase) != task:
            return False
    except Invalid:
        return False
    if item["released"]:
        stream = p.intake() and phase == latest_plan(p.meta)
        if not (stream or p.standard_addition(phase)) or p.intake_issue(task):
            return False
    return item["scope"] == proposal_scope(p, task)


''')
    if revision == "0ab2d00e3":
        return earlier_program(program, stock, revision)

    # Undo the Lead inbox, routing and timing additions in reverse order.
    # This fixture is test-only. Verify the entire template against the release
    # hash, even in an exported kit without a Git checkout.
    restore(b'    "timers": ("Lead timers"', b'    "home": ("Plan"')
    restore(b'        ui.row("Lead requests"', b'    gate = m["gate"]',
            b'        ui.row("Lead requests", inbox_summary(m))\n')
    restore(b'    ui.row("Team operations"', b'    if m.get("budgets"',
            b'    ui.row("Team operations", "Urgent work, time budgets and the Lead inbox. " + inbox_summary(m))\n')
    restore(b'                    mode', b'            elif kind',
            b'                    ui.row("Free mode", "Approval adds this exact task to the open phase. Work may begin immediately.")\n')
    restore(b'          and "latest_reminder"', b'          and "1"',
            b'          and "latest_reminder" not in item and "reminder_for" not in item and not m.get("reminder") and not m["paused"]\n')
    restore(b'    if len(ui.actions) < 6:\n        def', b'    ui.action("operations"')
    restore(b'        if delayed_request', b'        ui.row(f"#{item[\'id\']}',
            b'        if delayed_request(item, at):\n'
            b'            status += " / 20 min or more"\n')
    restore(b'            if (automatic', b'            else:',
            b'            if (automatic or p.intake(selected=True)) and (issue := ui.operator_issue(candidate)):\n'
            b'                ui.row("Intake unavailable", issue)\n'
            b'            elif automatic and (p.intake_issue(candidate) or p.estimate([candidate], consult=True) + m["effects"] > EFFECTS):\n'
            b'                ui.row("Automatic approval unavailable", "Check the route and remaining budget for the Lead and task.")\n')
    restore(b'        standard = p.standard_addition(m["selected"]', b'            label',
            b'        if len(p.tasks) < TASKS and (not p.phase()["released"] or p.intake(selected=True)):\n')
    restore(b'    ui.row("Lead inbox", inbox_summary', b'    automatic = p.automatic',
            b'    ui.row("Lead inbox", inbox_summary(m, at=at))\n'
            b'    if r := m.get("reminder"):\n'
            b'        ui.row("Reminders", f"Open question #{r[\'original\']} to stop reminders. {r[\'sent\']} of 4 reserved.")\n')
    restore(b'def lead_timers(ui):\n    p', b'def inbox(ui):\n    p')
    restore(b'    ui.row("Requests", inbox_summary', b'    ui.row("Time budgets"',
            b'    ui.row("Requests", inbox_summary(m))\n')
    restore(b'    if compact:\n        if', b'    if earlier:\n        text')
    restore(b'def task_timing(p, task, runs', b'    work, earlier',
            b'def task_timing(p, task, runs):\n')
    restore(b'    if p.draft(task) and', b'    if ui.editable')
    restore(b'    for label in ("Catalog"', b'        if len(rows',
            b'    for label in ("Catalog", "Roles", "Worker choice", "Priority", "Free mode", f"Urgent phase {t[\'phase\']}"):\n')
    restore(b'        ui.row("Worker choice"', b'    if t["reason"]',
            b'        ui.row("Worker choice", f"First assignment can go to slots {slot_list([t[\'owner\'], *options])}. "\n'
            b'               "Choose a slot to keep it fixed.")\n')
    restore(b'        phase = p.phase(t["phase"]', b'        ui.row(label',
            b'        label = f"Urgent phase {t[\'phase\']}" if "urgent_of" in p.phase(t["phase"]) else "Free mode"\n')
    restore(b'    elapsed = ""\n    if not', b'           + ("  /',
            b'    ui.row("Plan", f"{t[\'minutes\']} minutes  /  Attempt {t[\'ordinal\']}  /  Automatic limit {t[\'rounds\']}"\n')
    restore(b'def balancing_label(task', b'def full_task(ui):')
    restore(b'        hint += (" Balance', b'    ui.row("Phase',
            b'        hint += (" Balance only interchangeable worker accounts and folders. "\n'
            b'                 "Only compatible first assignments may move. Manual choices and checks stay fixed.")\n')
    restore(b'        rows.row(key + " balancing"', b'    return rows.view["rows"]',
            b'        rows.row(key + " balancing", "Other possible first workers  /  " + slot_list(options))\n')
    restore(b'                "standard_auto"', b'            and not',
            b'                "standard_auto"))\n')
    restore(b'                self.action("pause"', b'\n    def summary(self',
            b'                self.action("pause", "Pause assignments",\n'
            b'                            lambda: self.m.update(paused=True, last_pause=self.m["revision"] + 1))\n')
    restore(b'                self.action("resume"', b'            else:',
            b'                self.action("resume", "Resume assignments", lambda: self.m.update(paused=False))\n')
    restore(b'    if (kind == "add" or', b'        return candidate',
            b'    if item["scope"] == proposal_scope(p, task) and not p.issue(candidate):\n')
    restore(b'        if not current_addition', b'            return',
            b'        try:\n'
            b'            current = p.prepare(item["input"], phase_number=task["phase"])\n'
            b'        except Invalid:\n'
            b'            return\n'
            b'        if current != task:\n'
            b'            return\n'
            b'        if item["released"] and (not p.intake() or task["phase"] != latest_plan(m) or p.intake_issue(task)):\n')
    restore(b'def current_addition(p, item', b'def proposed_change')
    restore(b'            standard = p.standard_addition', b'                item["auto"]',
            b'            item["input"] = value\n'
            b'            activation = p.automatic(selected=True)\n'
            b'            if activation:\n'
            b'                # Count the consultation, its first start if necessary and\n'
            b'                # every still-unreserved task stage, sharing each start once.\n'
            b'                require(not p.intake_issue(task) and p.estimate([task], consult=True) + m["effects"] <= EFFECTS)\n')
    restore(b'        task = p.prepare(value', b'        text = f"Propose',
            b'        stream = p.intake(selected=True)\n'
            b'        require(not p.phase()["released"] or stream)\n'
            b'        task = p.prepare(value)\n'
            b'        require(not p.issue(task) and (not stream or not p.intake_issue(task)))\n')
    restore(b'    if "reminder" in m:\n        r.update', b'\n\ndef pending_order',
            b'    r.update(sent=r["sent"] + 1, latest=number, round=1 if number > r["latest"] + 1 else r["round"] + 1)\n')
    restore(b'    """The new request, budget', b'    items = m["inbox"]',
            b'    """The new request, budget and original question link commit with reserve()."""\n'
            b'    m = p.meta\n'
            b'    r = m["reminder"]\n')
    restore(b'    remaining = 0 if "reminder"', b'\n\ndef schedule_reminder',
            b'    remaining = 0 if len(items) > r["latest"] else r["round"]\n'
            b'    return max(r["since"], recent) + 60 * min(60, r["minutes"] * 2 ** remaining)\n')
    restore(b'    r = next_reminder(m)', b'    if (not r or m["paused"]',
            b'    r = m.get("reminder")\n')
    restore(b'def next_reminder(m):\n    """Pick', b'def reminder_time')
    restore(b'def lead_minutes(m):\n    value', b'    return f"{review}',
            b'def delayed_request(item, at):\n'
            b'    # Age starts at creation, including time queued before a possible send.\n'
            b'    return item["state"] in ("queued", "starting", "running") and at - item["created"] >= 20 * 60\n'
            b'\n'
            b'\n'
            b'def inbox_counts(items, at):\n'
            b'    review = sum(item["state"] in ("ready", "answered") for item in items)\n'
            b'    active = sum(item["state"] in ("queued", "starting", "running") for item in items)\n'
            b'    return review, active, sum(delayed_request(item, at) for item in items)\n'
            b'\n'
            b'\n'
            b'def inbox_summary(m, *, at=None):\n'
            b'    items = m.get("inbox", [])\n'
            b'    review, active, delayed = inbox_counts(items, now() if at is None else at)\n'
            b'    age = f" ({delayed} for 20 min or more)" if delayed else ""\n')
    restore(b'    return p.meta.get("reminder"', b'        item.get("auto_budget"',
            b'    return p.meta.get("reminder") or queued_letter(p.meta) or due_budget(p) or any(\n')
    restore(b'    review, _, delayed =', b'    elif review:\n        labels.append',
            b'    review, _, delayed = inbox_counts(inbox, now())\n'
            b'    if delayed:\n'
            b'        replies = f" / {review} to review" if review else ""\n'
            b'        labels.append(f"Lead inbox / {delayed} pending 20 min or more{replies}. Open Workflow / Team operations.")\n')
    restore(b'                    task.update', b'                task.update(state="running"',
            b'                    task.update(moved_from=task["owner"], moved_to=slot, owner=slot)\n')
    restore(b'            if (item["kind"]', b'            if item["kind"]')
    restore(b'    assignment = task\n    if', b'        finish(p, task',
            b'    if task and (issue := p.issue(dict(task, owner=slot) if kind == "work" else task)):\n')
    restore(b'        if not manual and', b'        choices =')
    restore(b'    def test_exchange(self', b'    def alternatives')
    restore(b'\n    def standard_addition', b'\n    def closing_build')
    restore(b'        if policy := self.meta.get', b'        if r := self.meta.get')
    restore(b'            if "swap_test"', b'        last = self.phase')
    restore(b'            followups = m.pop', b'                m["revision"]',
            b'            if m.pop("reminder", None) or auto or standard or tools:\n')
    restore(b'\n\ndef enable_inbox(db):\n    """Older', b'\n\ndef enable_automation')
    restore(b'MAX_LEVEL = 25', b'\n\ndef checkpoint_version',
            b'MAX_LEVEL = 23\n')
    if revision == "a9c6ce230":
        return earlier_program(program, stock, revision)

    restore(b"                # A quick pause", b"\n    def summary(self):",
            b'                self.action("pause", "Pause assignments", lambda: self.m.update(paused=True))\n')
    if revision == "b62ed09f3":
        return earlier_program(program, stock, revision)

    restore(b"    def alongside(", b'        if m["proposal"] and', b'''    def next_job(self):
        m = self.meta
        if m["paused"] or m["error"] or m["gate"] or any(
                row["state"] == "missing" for row in self.pending.values()):
            return
        busy = {row["slot"] for row in self.pending.values()}
        lead_free = 1 not in busy and 1 not in m.get("stale_slots", ())
''')
    restore(b"        if gate:\n            ready =", b"        ready.sort(key=",
            b"        # Drain submitted work before starting another job. Gates run alone.\n")
    restore(b"                candidate = dict(task=", b"            if consult_ready and",
            b"                return None if busy else (t, kind, 0)\n")
    restore(b'        elif gate and not m["paused"]', b"        elif gate:\n")
    stock = stock.replace(b"if not gate and 1 not in busy and budget_ready", b"if 1 not in busy and budget_ready")
    stock = stock.replace(b'        require(not m["gate"])\n', b'')
    stock = stock.replace(b'            if m.get("local_tools") or ui.source_operator:\n', b'            else:\n')
    stock = stock.replace(b"reassignments(p, task, standby=True)", b"reassignments(p, task)")
    stock = stock.replace(b"reassignments(p, task, *, standby=False)", b"reassignments(p, task)")
    restore(b'            or m["error"] or (m["gate"] and not (standby', b"or p.wait(task) or not editable",
            b'            or m["error"] or m["gate"] ')
    if revision == "a9a544373":
        stock = (stock.replace(b"Command requires a reviewed tool. Run console.py installed attach on Linux or macOS.",
                               b"Command requires a reviewed Linux source operator. Attach the kit with console.py installed attach.")
                 .replace(b"Build and Land require the matching kit on Linux or macOS.",
                          b"Build and Land require the Linux source operator.")
                 .replace(b"script and exit codes in the attached kit.", b"script and exit codes in the Linux kit."))
    return earlier_program(program, stock, revision)


def earlier_program(program, stock, revision):
    if hashlib.sha256(stock).hexdigest() != configure.PREVIOUS_DESKTOP_SHA256[revision]:
        raise AssertionError(f"Different historical WhiteWh program for {revision}")
    marker = b"\nMESSAGE_BYTES = "
    return program[:program.index(marker)] + stock[stock.index(marker):]


class NewTeam(unittest.TestCase):
    def test_only_exact_previous_desktop_templates_and_canonical_settings_are_recognized(self):
        _, program = self.prepare(plan())
        pre_limit = {"0ab2d00e3", "a9c6ce230", "b62ed09f3", "e171a0aca", "a9a544373"}
        self.assertEqual(set(configure.PRE_LIMIT_DESKTOP_SHA256), pre_limit)
        for revision in configure.PREVIOUS_DESKTOP_SHA256:
            with self.subTest(revision=revision):
                stock = previous(configure.BASE.read_bytes(), revision)
                self.assertTrue(configure.recognized(stock, installed=True))
                self.assertFalse(configure.recognized(stock))
                larger = previous(configure.render(4, operations=129), revision)
                legacy = larger.replace(b',"operationLimit":"129"', b"", 1)
                self.assertTrue(configure.recognized(legacy, installed=True))
                self.assertEqual(configure.recognized(larger, installed=True), revision not in pre_limit)
                keyed = configure.desktop_variant(larger, "docs")
                self.assertEqual(configure.recognized(keyed, desktop_key="docs", installed=True),
                                 revision not in pre_limit)
                plain = previous(program, revision)
                named = configure.desktop_variant(plain, "docs")
                self.assertTrue(configure.recognized(plain, installed=True))
                self.assertTrue(configure.recognized(named, desktop_key="docs", installed=True))
                self.assertFalse(configure.recognized(named, desktop_key="other", installed=True))
                self.assertFalse(configure.recognized(named, desktop_key="docs"))
                for changed in (named + b" ", named.replace(b"TARGET_COUNT = ", b"TARGET_COUNT  = "),
                                named.replace(b"PLAN = ", b"PLAN  = "), named.replace(b"import re", b"import os"),
                                named.replace(b"RESULT_TEXT_BYTES = 0", b"RESULT_TEXT_BYTES = 00")):
                    self.assertFalse(configure.recognized(changed, desktop_key="docs", installed=True))

    def test_installed_program_keeps_its_own_size_limit_after_template_growth(self):
        prior = previous(configure.render(3, plan=plan(), findings=True), "e171a0aca")
        with patch.object(configure, "MAX_SIZE", len(prior)):
            self.assertTrue(configure.recognized(prior, installed=True))
            with self.assertRaisesRegex(ValueError, "exceeds"):
                configure.render(3, plan=plan(), findings=True)
        with patch.object(configure, "MAX_SIZE", len(prior) - 1):
            self.assertFalse(configure.recognized(prior, installed=True))

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.source, self.checkpoint = root / "team.json", root / "checkpoint"

    def prepare(self, data):
        self.source.write_bytes(data if isinstance(data, bytes) else json.dumps(data, ensure_ascii=False).encode())
        self.source.chmod(0o600)
        return configure.prepare_plan(self.source)

    def test_desktop_keys_are_external_to_the_draft_and_private_operator(self):
        data = plan()
        _, plain = self.prepare(data)
        for key in ("a", "new-2", "d" * 24):
            preview, named = configure.prepare_plan(self.source, desktop_key=key)
            self.assertEqual(preview["desktopPackage"], "whitewh.teams-" + key)
            self.assertNotEqual(named, plain)
            self.assertEqual(plain.partition(b"\n")[2], named.partition(b"\n")[2])
            self.assertFalse(configure.recognized(named))
            self.assertTrue(configure.recognized(named, desktop_key=key))
            self.assertFalse(configure.recognized(named, desktop_key="other"))
            self.assertFalse(configure.recognized(plain, desktop_key=key))
            self.assertFalse(configure.recognized(named + b"\n", desktop_key=key))
            self.assertFalse(configure.recognized(named.replace(b"WhiteWh Teams / ", b"WhiteWh Teams # ", 1),
                                                  desktop_key=key))
            self.assertEqual(preview["plan"], data)
        for key in ("", "2a", "-a", "1", "a-", "b.", "a" * 25, "док", "x\n", 'q"', "a/b", True, 9):
            with self.subTest(key=key), self.assertRaises(ValueError):
                configure.prepare_plan(self.source, desktop_key=key)
        self.assertEqual(configure.prepare_plan(self.source)[1], plain)
        with self.assertRaises(ValueError):
            self.prepare(dict(data, desktopKey="example"))

    def provider(self, program):
        # Only load our own trusted kit's output from the synthetic plans below.
        self.assertTrue(configure.recognized(program))
        module = types.ModuleType("whitewh_new_team")
        exec(compile(program, "<generated WhiteWh>", "exec"), module.__dict__)
        return module

    def assert_drafts(self, program, data):
        w = self.provider(program)
        report = w.native_step(self.checkpoint, self.fail)
        self.assertEqual((report["status"], report["effects"], report["pending"]), ("draft", 0, []))
        with w.store(self.checkpoint) as db:
            p = w.Project(db)
            m = p.meta
            self.assertEqual((m["name"], m["goal"], m["roles"]), (data["name"], data["goal"], data["members"]))
            self.assertFalse(m["targets"] or m["sessions"] or p.next_job())
            self.assertFalse(db.execute("SELECT 1 FROM decision LIMIT 1").fetchone())
            self.assertEqual(len(m["phases"]), len(data["phases"]))
            n = 0
            for number, phase in enumerate(data["phases"], 1):
                actual = p.phase(number)
                self.assertEqual((actual["name"], actual["barrier"]), (phase["name"], phase["barrier"]))
                self.assertFalse(actual["released"] or actual.get("auto"))
                for spec in phase["tasks"]:
                    n += 1
                    record = p.tasks[n]
                    self.assertEqual(record["phase"], number)
                    self.assertEqual({key: record[key] for key in spec}, spec)
            self.assertEqual(len(p.tasks), n)
        return w

    def test_free_intake_only_sets_last_draft_mode_without_approval_or_auto(self):
        data = dict(plan(), intake="free")
        _, program = self.prepare(data)
        w = self.assert_drafts(program, data)
        with w.store(self.checkpoint) as db:
            p = w.Project(db)
            self.assertFalse(p.phase(1).get("free"))
            self.assertTrue(p.phase(2)["free"])
            self.assertFalse(w.initial_plan(p))
            self.assertNotIn("auto", p.phase(2))
        for value in (True, False, None, "auto", "standard", [], {}):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.prepare(dict(data, intake=value))

    def test_literal_drafts_once_and_lost_add_reply_across_restart(self):
        data = plan()
        _, program = self.prepare(data)
        self.source.unlink()
        w = self.assert_drafts(program, data)
        view = w.view(self.checkpoint, PAGE)
        self.assertIn("add", {a["id"] for a in view["actions"]})
        event = dict(PAGE, revision=view["revision"], request=secrets.token_hex(16), id="add", value="New edit")
        w.command(self.checkpoint, event)  # Lose the reply after committing the edit.
        w = self.provider(program)
        self.assertEqual(w.outcome(self.checkpoint, {"request": event["request"]}), {"status": "applied"})
        self.assertEqual(w.command(self.checkpoint, event), {"status": "applied"})
        self.assertEqual(w.command(self.checkpoint, dict(event, value="Other")), {"status": "refused"})
        with w.store(self.checkpoint) as db:
            p = w.Project(db)
            self.assertEqual(p.tasks[4]["text"], "New edit")
            self.assertTrue(all(p.draft(t) for t in p.tasks.values()))
        _, other = self.prepare(dict(data, goal="Different installation"))
        with self.assertRaises(ValueError):
            self.provider(other).view(self.checkpoint, PAGE)
        self.assertEqual(w.native_step(self.checkpoint, self.fail)["total"], 4)

    def test_exact_limits_all_pipelines_and_global_dependencies(self):
        pipelines = ["code", "docs", "check", "release", "none", "solo", "desktop"]
        phases = [dict(name=str(i).zfill(48), barrier=True,
                       tasks=[task("x" * 96, criteria="é" * 6, owner=15, pipeline=pipelines[j % 7])
                              for j in range(8)]) for i in range(8)]
        phases[1]["tasks"][0].update(text="One", criteria="a" * 96, deps=list(range(1, 9)))
        data = dict(plan(), name="x" * 48, goal="é" * 60, members=[str(i).zfill(24) for i in range(16)],
                    phases=phases)
        raw = json.dumps(data).encode().ljust(65536)
        review, program = self.prepare(raw)
        self.assertEqual(review["slots"], 16)
        self.assert_drafts(program, data)
        phases[1]["tasks"][1]["deps"] = list(range(1, 10))
        with self.assertRaises(ValueError):
            self.prepare(data)
        phases[1]["tasks"][1]["deps"] = []
        phases[-1]["tasks"].append(task("Too many"))
        with self.assertRaises(ValueError):
            self.prepare(data)

    def test_exact_objects_types_limits_and_no_authority_fields(self):
        bad = [
            dict(format=["whitewh.team/2"], name=["", "x" * 49, " padded"], goal=[None, "x" * 97, "é" * 61],
                 members=[["A", "B"], ["A", "A", "B"], ["A", "B", "x" * 25], ["A", {}, "C"],
                          list("abcdefghijklmnopq")], phases=[[], plan()["phases"][:1] * 9],
                 targets=[["host"]], commands=[[dict(id="approve")]]),
            dict(name=["", "x" * 49], barrier=[False, 1, None], tasks=[[], {}], released=[True], auto=[True]),
            dict(text=["", "x\ny", "x" * 97], criteria=[False, "x" * 97],
                 owner=[True, 1, 3, 2.0], minutes=[False, True, 0, 1441, 1.0], pipeline=["land", []],
                 deps=["1", [True], [1.0], [0], [1, 1], [2, 1], [3], [4]], state=["accepted"], routes=[[2]])]
        for level, fields in enumerate(bad):
            data = plan()
            obj = (data, data["phases"][0], data["phases"][1]["tasks"][0])[level]
            original = obj.copy()
            for key, values in fields.items():
                for value in values + ([...] if key in original else []):
                    with self.subTest(level=level, field=key, invalid=value):
                        obj.clear()
                        obj.update(original)
                        if value is ...:
                            del obj[key]
                        else:
                            obj[key] = value
                        with self.assertRaises(ValueError):
                            self.prepare(data)

    def test_file_bound_and_ambiguous_documents(self):
        raw = json.dumps(plan()).encode()
        for doc in (raw.ljust(65537), b'{"members": [],' + raw[1:], raw + raw, b"\xff", b"[]"):
            with self.subTest(size=len(doc)), self.assertRaises(ValueError):
                self.prepare(doc)

    def test_review_pins_the_exact_file_and_cli_cannot_substitute_or_replace(self):
        data = plan()
        review, program = self.prepare(data)
        pin = hashlib.sha256(program).hexdigest()
        self.assertEqual((review["sha256"], review["bytes"], review["slots"]), (pin, len(program), 3))
        self.assertEqual(review["plan"], data)
        self.assertFalse(configure.recognized(program + b"\nraise RuntimeError()\n"))
        cli = [sys.executable, "-IB", configure.__file__, "--plan", self.source]
        self.assertEqual(json.loads(subprocess.check_output(cli, timeout=10)), review)
        output = self.source.with_name("reviewed.py")
        write = [*cli, "--output", output]
        approved = [*write, "--expect", pin]
        self.prepare(dict(data, goal="Changed since review"))
        for cmd in (cli + ["--slots", "3"], write, approved):
            self.assertNotEqual(subprocess.run(cmd, capture_output=True, timeout=10).returncode, 0)
            self.assertFalse(output.exists())
        self.assertEqual(self.prepare(data), (review, program))
        self.assertEqual(json.loads(subprocess.check_output(approved, timeout=10))["sha256"], pin)
        self.assertEqual(output.stat().st_mode & 0o777, 0o600)
        self.assertEqual(output.read_bytes(), program)
        self.assertNotEqual(subprocess.run(approved, capture_output=True, timeout=10).returncode, 0)
