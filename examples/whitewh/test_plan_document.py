"""A desktop plan document can populate one empty team but cannot release work."""

import hashlib
import json
import unittest
from unittest.mock import patch

import configure
import import_fork
import test_import_fork
import test_new_team
from test_plan_approval import plan, task
import test_whitewh as base
import whitewh as w


PAGE = dict(base.PAGE, features=["input.document/1"])
IMPORT = "import-plan"


def document(data):
    return json.dumps(data, ensure_ascii=False, indent=2)


class PlanDocument(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()

    def designer(self):
        self.app.click("designer", location=PAGE)

    def event(self, data, location=PAGE):
        return dict(self.app.form(IMPORT, location=location), document=document(data))

    def state(self):
        # A refused command may record its outcome, never change the plan or work journals.
        with w.reader(self.app.path) as db:
            return [db.execute(sql).fetchall() for sql in (
                "PRAGMA user_version", "SELECT * FROM team", "SELECT * FROM task ORDER BY number LIMIT 65",
                "SELECT * FROM attempt ORDER BY rowid LIMIT 8", "SELECT * FROM stage_run ORDER BY rowid LIMIT 8")]

    def unchanged(self, event, status="refused"):
        before = self.state()
        self.assertEqual(w.command(self.app.path, event), {"status": status})
        self.assertEqual(self.state(), before)

    def unavailable(self, location=PAGE):
        self.assertNotIn(IMPORT, self.app.offers(location))
        self.unchanged(self.event(plan([task(1)]), location))

    def drafts(self, data):
        report = w.native_step(self.app.path, self.fail)
        self.assertEqual((report["status"], report["effects"], report["pending"]), ("draft", 0, []))
        with w.store(self.app.path) as db:
            p = w.Project(db)
            m = p.meta
            self.assertEqual((m["screen"], m["selected"], m["page"], m["focus"]), ("home", 1, 0, 0))
            self.assertEqual((m["name"], m["goal"], m["roles"]), (data["name"], data["goal"], data["members"]))
            self.assertFalse(m["targets"] or m["sessions"] or m["bound"] or p.next_job())
            self.assertEqual(len(m["phases"]), len(data["phases"]))
            number = 0
            for i, group in enumerate(data["phases"], 1):
                phase = p.phase(i)
                self.assertEqual((phase["name"], phase["barrier"]), (group["name"], group["barrier"]))
                self.assertFalse(phase["released"] or phase.get("auto") or phase.get("intake"))
                for spec in group["tasks"]:
                    number += 1
                    actual = p.tasks[number]
                    self.assertTrue(p.draft(actual))
                    self.assertEqual(actual["phase"], i)
                    self.assertEqual({key: actual[key] for key in spec}, spec)
            self.assertEqual(len(p.tasks), number)
            self.assertIsNone(db.execute("SELECT 1 FROM attempt LIMIT 1").fetchone())
            self.assertIsNone(db.execute("SELECT 1 FROM stage_run LIMIT 1").fetchone())

    def test_only_designer_offers_a_document_and_only_to_capable_pages(self):
        self.assertEqual(w.API.get("input.document"), 1)
        self.unavailable()
        self.designer()
        for location in (base.PAGE, dict(base.PAGE, features=["input.edit/1"]),
                         dict(PAGE, surface="tab", selection=base.token(), member=base.token())):
            self.unavailable(location)
        for features in ("input.document/1", ["input.document/10"], {"input.document/1": 1},
                         None, 1, [["input.document/1"]]):
            with self.subTest(features=features):
                self.unavailable(dict(base.PAGE, features=features))
        actions = self.app.view(PAGE)["actions"]
        offer = next(a for a in actions if a["id"] == IMPORT)
        self.assertEqual(set(offer), {"id", "label", "input", "document"})
        self.assertEqual(offer["document"], {"maxBytes": 65536})
        event = self.event(plan([task(1)]))
        for change in (dict(value="also a value"), dict(id="name", value="Rename"), dict(id="home"),
                       dict(document=None), dict(document=plan([task(1)]))):
            self.unchanged(dict(event, request=base.token(), **change))
        self.unchanged(self.app.form(IMPORT, location=PAGE))
        self.unchanged(self.app.form(IMPORT, "value only", PAGE))
        self.app.click("home", location=PAGE)
        self.designer()
        self.unchanged(event, "stale")
        self.assertEqual(w.outcome(self.app.path, event), {"status": "stale"})
        self.assertIn(IMPORT, self.app.offers(PAGE))

    def test_designer_preserves_all_other_actions_within_the_host_limit(self):
        desktop = dict(base.PAGE, features=["input.document/1", "input.edit/1", "input.choices/1", "graph.edit/1"])
        self.app.click("designer", location=desktop)
        ordinary = {"name", "goal", "members", "catalog", "session", "templates", "home"}
        self.assertEqual(set(self.app.offers(base.PAGE)), ordinary)
        self.assertEqual(set(self.app.offers(desktop)), ordinary | {IMPORT})
        self.app.click("members", location=desktop)
        self.unavailable(desktop)
        self.app.click("designer", location=desktop)
        self.assertIn(IMPORT, self.app.offers(desktop))
        self.app.click("goal", "Update the field guide", desktop)
        self.assertEqual(set(self.app.offers(desktop)), ordinary | {"suggest"})
        self.unavailable(desktop)

    def test_utf8_limit_literal_titles_and_recovery_of_one_exact_import(self):
        self.designer()
        data = plan([dict(task(1), text='[1] Literal "café" 🌕')], [task(2, "desktop", [1])], barrier=False)
        event = self.event(data)
        event["document"] += " " * (65536 - len(event["document"].encode()))
        self.assertEqual(len(event["document"].encode()), 65536)
        self.unchanged(dict(event, request=base.token(), document=event["document"] + " "))
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.assertEqual(w.outcome(self.app.path, event), {"status": "applied"})
        self.drafts(data)
        self.assertIn("review-plan", self.app.offers(PAGE))
        self.assertIn("approve", self.app.offers(PAGE))
        self.unchanged(event, "applied")
        self.unchanged(dict(event, document=document(data)))
        self.unchanged(dict(event, document=document(dict(data, goal="Different goal"))))
        self.unchanged(dict(event, sourceOperator=1))
        self.unchanged(dict(event, request=base.token()), "stale")
        self.assertEqual(w.outcome(self.app.path, event), {"status": "applied"})
        self.designer()
        self.unavailable()
        digest = hashlib.sha256(event["document"].encode()).hexdigest()
        self.assertIn(digest, [r["value"] for r in self.app.view(PAGE)["rows"]])

    def test_only_a_separate_approval_can_dispatch_imported_work(self):
        self.designer()
        data = plan([task(1), dict(task(2, deps=[1]), owner=2)])
        event = self.event(data)
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        self.unchanged(dict(self.app.form("approve", location=PAGE), document=event["document"]))
        self.drafts(data)
        self.assertFalse(self.app.owner.calls or self.app.owner.requests)
        self.app.click("approve", location=PAGE)
        self.assertEqual(self.app.state("done")["completed"], 2)
        self.assertEqual(list(self.app.owner.requests), ["start-2", "work-1-1", "start-4", "review-1-1",
                                                        "work-2-1", "review-2-1"])
        self.unchanged(event, "applied")

    def test_extended_three_slot_program_accepts_details_without_enabling_intake(self):
        guest = test_new_team.NewTeam().provider(configure.render(3, findings=True))
        data = dict(plan([dict(task(1), details="Read the first page. " * 12 + "Report only.")]),
                    intake="free", members=["Lead", "Writer", "Reviewer"])
        with patch.object(base, "w", guest):
            self.designer()
            self.assertEqual(guest.command(self.app.path, self.event(data)), {"status": "applied"})
            self.assertEqual(guest.native_step(self.app.path, self.fail)["status"], "draft")
            with guest.store(self.app.path) as db:
                p = guest.Project(db)
                self.assertEqual(p.tasks[1]["details"], data["phases"][0]["tasks"][0]["details"])
                self.assertTrue(p.phase()["free"])
                self.assertFalse(p.intake() or p.automatic() or p.phase()["released"] or p.next_job())

    def test_all_64_tasks_fit_only_when_the_full_plan_fits_the_operation_budget(self):
        self.designer()
        items = [task(i, "none" if i <= 2 else "docs") for i in range(1, 65)]
        data = plan(items[:32], items[32:])
        self.assertEqual(w.validate_plan(data)["operations"], 129)
        self.unchanged(self.event(data))
        items[2]["pipeline"] = "none"
        self.assertEqual(w.validate_plan(data)["operations"], 128)
        self.assertEqual(w.command(self.app.path, self.event(data)), {"status": "applied"})
        self.drafts(data)
        self.app.view(PAGE)

    def test_invalid_or_ambiguous_documents_leave_the_original_offer_usable(self):
        self.designer()
        event = self.event(plan([task(1)]))
        raw = event["document"]
        invalid = ["", "[]", raw[:-1], raw + raw, "[" * 2000 + "]" * 2000,
                   r'{"n\u0061me":"other",' + raw[1:],
                   raw.replace('"owner": 2', '"owner": 3, "owner": 2'),
                   raw.replace('"owner": 2', '"owner": 2.0'),
                   raw.replace("Field guide", r"\ud800")]
        for i, text in enumerate(invalid):
            with self.subTest(case=i):
                self.unchanged(dict(event, document=text, request=base.token()))
        refused = dict(event, request=base.token(), document=raw[:-1])
        self.unchanged(refused)
        self.unchanged(dict(refused, document=raw))
        self.assertEqual(w.outcome(self.app.path, refused), {"status": "refused"})
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})

    def test_reject_incompatible_rosters_messages_dependencies_and_execution_fields(self):
        self.designer()
        data = plan([task(1)])
        for bad in (dict(data, members=["Lead", "Worker", "Reviewer"]),
                    dict(data, targets=self.app.owner.targets), dict(data, sourceOperator=1),
                    dict(data, phases=[dict(data["phases"][0], released=True)]),
                    dict(data, phases=[dict(data["phases"][0], auto=True)])):
            with self.subTest(plan=bad):
                self.unchanged(self.event(bad))
        for edit in (dict(owner=4), dict(deps=[2]), dict(deps=[1, 1]), dict(deps=[True]),
                     dict(pipeline="land"), dict(routes=[0, 2, 0]), dict(state="accepted"),
                     dict(details="Needs an extended program"), dict(text="é" * 54, criteria="x")):
            with self.subTest(edit=edit):
                self.unchanged(self.event(plan([task(1)], [dict(task(2), **edit)])))
        self.assertIn(IMPORT, self.app.offers(PAGE))

    def test_desktop_cannot_import_operator_stages_even_in_later_phases(self):
        self.designer()
        data = plan([task(1)], [task(2, "release", [1])])
        for location in (PAGE, dict(PAGE, sourceOperator=True), dict(PAGE, sourceOperator="1")):
            self.unchanged(self.event(data, location))
        # Exercise the actual route, independently of the name of the built-in release pipeline.
        with patch.dict(w.CATALOG, {"docs": ["review", "land"]}):
            self.app.path = self.app.path.with_name("landing")
            self.designer()
            self.unchanged(self.event(plan([task(1)])))

    def test_modified_or_seeded_installations_cannot_be_replaced(self):
        self.designer()
        self.app.click("name", "Already configured", PAGE)
        self.unavailable()
        self.app.path = self.app.path.with_name("draft")
        self.app.click("add", "Existing work", PAGE)
        self.designer()
        self.unavailable()
        # macOS can place this temporary fixture under the /var symlink.
        archive = self.app.path.parent.resolve(strict=True) / "archive"
        test_import_fork.fixture(archive, 3)
        history = import_fork.read_snapshot(archive, "team-1")
        for key, value in (("PLAN", plan([task(1)])), ("TRANSFER", history)):
            with self.subTest(program=key), patch.object(w, key, value):
                self.app.path = self.app.path.with_name(key)
                self.designer()
                self.unavailable()

    def test_recheck_targets_and_work_history_even_if_the_view_revision_did_not_change(self):
        for key in ("targets", "attempt", "stage_run"):
            with self.subTest(record=key):
                self.app.path = self.app.path.with_name(key)
                self.designer()
                event = self.event(plan([task(1)]))
                with w.store(self.app.path) as db:
                    if key == "targets":
                        meta = dict(w.team(db), targets=self.app.owner.targets)
                        db.execute("UPDATE team SET data=?", (w.encode(meta),))
                    elif key == "attempt":
                        db.execute("INSERT INTO attempt VALUES(1,1,2,'accepted',1,2,NULL)")
                    else:
                        db.execute("INSERT INTO stage_run(id,task,ordinal,kind,slot,state,started,ended) "
                                   "VALUES('work-1-1',1,1,'work',2,'confirmed',1,2)")
                self.assertNotIn(IMPORT, self.app.offers(PAGE))
                self.unchanged(event)
