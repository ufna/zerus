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
        for revision in configure.PREVIOUS_DESKTOP_SHA256:
            with self.subTest(revision=revision):
                stock = previous(configure.BASE.read_bytes(), revision)
                self.assertTrue(configure.recognized(stock, installed=True))
                self.assertFalse(configure.recognized(stock))
                self.assertFalse(configure.recognized(previous(configure.render(4, operations=129), revision),
                                                      installed=True))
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
