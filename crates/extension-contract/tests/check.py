"""Black-box tests for the offline check and author examples using synthetic input."""

from functools import lru_cache
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import unittest


CRATE = Path(__file__).resolve().parents[1]
SAMPLES = CRATE.parents[1] / "client/src/extensions/examples"
FLEET = SAMPLES / "fleet-review.json"
REMOTE_INPUTS = ("https://private.invalid/qa.json", "//private/qa.json", r"\\private\share\qa.json")
FINGERPRINTS = {
    CRATE / "examples/board.json": "2b3efeb3cb486b3da0cf8ea8dcfcdce630a6acac7ebc832ea3b762de7362dd9c",
    CRATE / "examples/workflow.json": "46fd5a2f55f1963667bae6ffc4c451345aed3a1000987451df83d7463cda92a8",
    CRATE / "examples/studio.json": "3e3b8dba452bb1ba6aaef5b21003c67e022e2548341796627a24061c23466058",
    CRATE / "examples/phase-progress.json": "c97a16c9ae71dca2ce9388649d3999a076a36649061d89e96c4f6aa63bed5224",
    CRATE / "examples/tool-outcomes.json": "19ff42fe68f0b2aeae621bc9654d298748e2b53ea0d185ab99577b2ac573732d",
    CRATE / "examples/widget.json": "d73450bc814edc896b3ef7bbb7bb4e02c68272961b46828c34e4172c2dda3ce3",
    FLEET: "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d",
    SAMPLES / "background.json": "aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe",
    SAMPLES / "inspector.json": "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47",
    SAMPLES / "activity.json": "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c",
    SAMPLES / "activity-groups.json": "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6",
    SAMPLES / "tool-outcomes-widget.json": "f89bd2bedf7072005a3d4c17c26a0836611debcd2dfa7a7a0a5404a8b985a7bc",
    SAMPLES / "message-mix-widget.json": "946638568efb016dcc8e61b1ce0265799399d12b1070b8146c46dca1d86573b3",
}


@lru_cache(maxsize=1)
def binaries():
    # Resolve both executables through Cargo once, including custom target directories.
    result = subprocess.run(
        ["cargo", "build", "--quiet", "--offline", "--locked", "--message-format=json-render-diagnostics",
         "--example", "check", "--example", "author"],
        cwd=CRATE, stdout=subprocess.PIPE, check=True, timeout=300,
    )
    return {
        row["target"]["name"]: row["executable"]
        for row in map(json.loads, result.stdout.splitlines())
        if row.get("executable")
    }


def example(name, *args, data=b""):
    return subprocess.run(
        [binaries()[name], *args],
        cwd=CRATE,
        input=data,
        capture_output=True,
        timeout=120,
    )


def check(*args, data=b""):
    return example("check", *args, data=data)


def author(*args, data=b""):
    return example("author", *args, data=data)


class CheckPackage(unittest.TestCase):
    def rejected(self, result, code):
        self.assertEqual(result.returncode, 2 if code == "usage" else 1)
        self.assertEqual(result.stdout, b"")
        self.assertEqual(result.stderr.splitlines(), [b'{"error":"' + code.encode() + b'"}'])

    def report(self, result, status=0):
        self.assertEqual(result.returncode, status, result.stderr)
        self.assertEqual(result.stderr, b"")
        self.assertEqual(len(result.stdout.splitlines()), 1)
        return json.loads(result.stdout)

    def test_quick_start_manifest_matches_the_documented_report(self):
        readme = (CRATE / "README.md").read_text(encoding="utf-8")
        manifest, report = re.findall(r"```json\n(.*?)\n```", readme, re.DOTALL)
        result = check("-", data=manifest.encode())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), json.loads(report))
        for digest in FINGERPRINTS.values():
            self.assertIn("--expect-sha256 " + digest, readme)

    def test_examples_round_trip_through_files_and_reordered_stdin(self):
        for path, digest in FINGERPRINTS.items():
            manifest = json.loads(path.read_bytes())
            expected = {
                "id": manifest["id"],
                "version": manifest["version"],
                "digest": digest,
                "features": manifest["requires"]["features"],
                "permissions": manifest["permissions"],
            }
            for result in [
                check(path),
                check("--expect-sha256", digest.upper(), "-",
                      data=json.dumps(manifest, sort_keys=True).encode()),
            ]:
                self.assertEqual(self.report(result), expected)
                compact = json.dumps(expected, sort_keys=True, separators=(",", ":")).encode()
                self.assertEqual(result.stdout, compact + b"\n")

    def test_contracts_match_the_author_table(self):
        contracts = self.report(check("--contracts", data=b"ignored"))
        self.assertEqual(len(contracts), 7)
        self.assertEqual({entry["slot"]: entry["minor"] for entry in contracts}, {
            "overview.metric/1": 0, "sessions.view/1": 0, "session.inspector/1": 3, "teams.phase/1": 0,
            "workspace.page/1": 2, "session.tab/1": 0, "session.widget/1": 0,
        })
        readme = (CRATE / "README.md").read_text(encoding="utf-8")
        rows = re.findall(r"^\| `([^`]+/1)` \| `([^`]+/1)` \| `([^`]+/1)` \|$", readme, re.M)
        self.assertEqual(len(rows), 13)
        introduced = {"activity.breakdown/1": 1, "activity.groups/1": 2}
        for entry in contracts:
            self.assertEqual(set(entry), {"slot", "minor", "queries"})
            self.assertCountEqual(entry["queries"], [
                {"query": query, "permission": permission, "since": introduced.get(query, 0)}
                for slot, query, permission in rows if slot == entry["slot"]
            ])

    def test_implicit_and_explicit_minor_requirements(self):
        for name, required in [("inspector", 0), ("activity", 1), ("activity-groups", 2)]:
            path = SAMPLES / (name + ".json")
            self.assertEqual(self.report(check("--compatibility", path)), [
                {"slot": "session.inspector/1", "required": required, "supported": 3},
            ])
        path = SAMPLES / "inspector.json"
        manifest = json.loads(path.read_bytes())
        manifest["requires"]["minimum"] = [{"slot": "session.inspector/1", "minor": 2}]
        data = json.dumps(manifest).encode()
        self.assertEqual(self.report(check("--compatibility", "-", data=data)), [
            {"slot": "session.inspector/1", "required": 2, "supported": 3},
        ])
        strict = self.report(check("-", data=data))
        self.assertNotEqual(strict["digest"], FINGERPRINTS[path])
        self.assertEqual(strict["permissions"], manifest["permissions"])

    def test_newer_minor_reports_all_slots_in_first_use_order(self):
        manifest = json.loads((SAMPLES / "background.json").read_bytes())
        for name in ("activity-groups", "inspector"):
            part = json.loads((SAMPLES / (name + ".json")).read_bytes())
            manifest["contributes"].append(part["contributes"][0])
            manifest["permissions"].append(part["permissions"][0])
        # Reverse the registry order and separate the two inspector queries.
        for field in ("contributes", "permissions"):
            manifest[field] = [manifest[field][i] for i in [2, 1, 3, 0]]
        slots = ["session.inspector/1", "sessions.view/1", "overview.metric/1"]
        manifest["requires"]["features"] = slots + [item["query"] for item in manifest["contributes"]]
        manifest["requires"]["minimum"] = [
            {"slot": slots[0], "minor": 1}, {"slot": slots[2], "minor": 65535},
        ]
        data = json.dumps(manifest).encode()
        self.assertEqual(self.report(check("--compatibility", "-", data=data), 3), [
            {"slot": slots[0], "required": 2, "supported": 3},
            {"slot": slots[1], "required": 0, "supported": 0},
            {"slot": slots[2], "required": 65535, "supported": 0},
        ])
        self.rejected(check("-", data=data), "incompatible")
        manifest["permissions"].pop()
        self.rejected(check("--compatibility", "-", data=json.dumps(manifest).encode()), "permissions")

    def test_malformed_minimum_and_raw_input_never_produce_a_partial_report(self):
        raw = (SAMPLES / "background.json").read_bytes()
        a = {"slot": "overview.metric/1", "minor": 1}
        b = {"slot": "sessions.view/1", "minor": 1}
        for minimum in [
            None, [], a, [a, a], [b, a], [{"slot": "session.inspector/1", "minor": 1}],
            [{**a, "extra": True}], [{"slot": a["slot"]}],
            *[[{**a, "minor": bad}] for bad in [0, -1, 65536, True, "2", 1.5]],
        ]:
            with self.subTest(minimum=minimum):
                manifest = json.loads(raw)
                manifest["requires"]["minimum"] = minimum
                data = json.dumps(manifest).encode()
                self.rejected(check("--compatibility", "-", data=data), "invalid")
        self.rejected(check("--compatibility", "-", data=b'{"schema":1,' + raw[1:]), "invalid")
        self.rejected(check("--compatibility", "-", data=raw.ljust(65536) + b"\xff"), "limit")
        manifest = json.loads(raw)
        manifest["contributes"][0]["slot"] = "overview.metric/2"
        self.rejected(check("--compatibility", "-", data=json.dumps(manifest).encode()), "incompatible")

    def test_usage_and_failure_reports_do_not_echo_inputs(self):
        help_text = check("--help")
        self.assertEqual(help_text.returncode, 0)
        self.assertIn(b"--expect-sha256", help_text.stdout)
        self.assertIn(b"--contracts", help_text.stdout)
        self.assertIn(b"--compatibility", help_text.stdout)
        self.rejected(check(), "usage")
        self.rejected(check("--contracts", FLEET), "usage")
        self.rejected(check("--compatibility"), "usage")
        self.rejected(check("--compatibility", "--contracts"), "usage")
        self.rejected(check("--compatibility", "--expect-sha256", "0" * 64, FLEET), "usage")
        self.rejected(check("first", "private-argument"), "usage")
        self.rejected(check("--expect-sha256", "private-value", FLEET), "usage")
        for path in REMOTE_INPUTS:
            self.rejected(check(path), "usage")
        self.rejected(check(CRATE / "private-missing-file.json"), "io")
        self.rejected(check(CRATE), "io")
        self.rejected(check("--expect-sha256", "0" * 64, FLEET), "digest_mismatch")
        self.rejected(check("-", data=b"private-data\xff"), "invalid")

    def test_strict_original_input_and_grants(self):
        raw = FLEET.read_bytes()
        self.rejected(check("-", data=b'{"schema":1,' + raw.lstrip()[1:]), "invalid")
        for key, value, code in [
            ("version", "01.0.0", "version"),
            ("permissions", ["private-scope"], "permissions"),
            ("requires", {"extensions": 1, "features": []}, "incompatible"),
            ("private-extra", "unknown", "invalid"),
        ]:
            manifest = json.loads(raw)
            manifest[key] = value
            self.rejected(check("-", data=json.dumps(manifest).encode()), code)

    def test_limit_counts_original_bytes_before_utf8_validation(self):
        at_cap = FLEET.read_bytes().ljust(65536)
        self.assertEqual(check("-", data=at_cap).returncode, 0)
        self.rejected(check("-", data=at_cap + b"\xff"), "limit")

    def test_activity_card_cannot_request_a_snapshot_or_extra_access(self):
        manifest = json.loads((SAMPLES / "activity.json").read_bytes())
        manifest["permissions"].append("activity.snapshot.write/1")
        self.rejected(check("-", data=json.dumps(manifest).encode()), "permissions")
        manifest["permissions"].pop()
        manifest["contributes"][0]["snapshot"] = {"private-field": "private-value"}
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")

    def test_activity_rules_change_the_fingerprint_without_new_permissions(self):
        source = SAMPLES / "activity-groups.json"
        manifest = json.loads(source.read_bytes())
        rules = manifest["contributes"][0]["rules"]
        rules["display"] = "counts"
        rules["groups"].append({"id": "interrupts", "kinds": ["Interrupt"]})
        updated = json.dumps(manifest).encode()
        self.rejected(check("--expect-sha256", FINGERPRINTS[source], "-", data=updated),
                      "digest_mismatch")
        result = check("-", data=updated)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["permissions"], ["activity.groups.render/1"])
        rules["groups"][-1]["kinds"] = ["AgentMessage"]
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")
        rules["groups"][-1]["kinds"] = ["private-kind"]
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")


class AuthorPackage(unittest.TestCase):
    def report(self, result, status=0):
        self.assertEqual(result.returncode, status, result.stderr)
        self.assertEqual(result.stderr, b"")
        return json.loads(result.stdout)

    def rejected(self, result, code, path="$"):
        self.assertEqual(result.returncode, 2 if code == "usage" else 1, result.stderr)
        self.assertEqual(result.stdout, b"")
        self.assertNotIn(b"private", result.stderr)
        issue = json.loads(result.stderr)
        self.assertEqual((issue["error"], issue["path"]), (code, path), issue)
        self.assertTrue(issue["hint"])
        return issue

    def init(self, template):
        return self.report(author("init", "example.qa", template))

    def test_templates_match_validator_and_render_synthetic_examples(self):
        slots = {"overview": ["overview.metric/1"], "background": ["sessions.view/1"],
                 "inspector": ["session.inspector/1"], "teams": ["teams.phase/1"],
                 "board": ["workspace.page/1", "session.tab/1"],
                 "workflow": ["workspace.page/1", "session.tab/1"]}
        for template, expected in slots.items():
            with self.subTest(template=template):
                manifest = self.init(template)
                self.assertEqual((manifest["id"], manifest["version"]), ("example.qa", "1.0.0"))
                data = json.dumps(manifest, sort_keys=True).encode()
                checked = self.report(check("-", data=data))
                preview = self.report(author("preview", "-", data=data))
                self.assertEqual({key: preview[key] for key in checked}, checked)
                self.assertEqual(preview["requirements"],
                                 self.report(check("--compatibility", "-", data=data)))
                self.assertTrue(preview["synthetic"])
                self.assertTrue(preview["compatible"])
                self.assertEqual(preview["limits"]["manifestBytes"], 65536)
                self.assertEqual(preview["limits"]["contributions"], 4)
                self.assertEqual([row["slot"] for row in preview["requirements"]], expected)
                self.assertEqual([c["query"] for c in preview["contributions"]],
                                 [c["query"] for c in manifest["contributes"]])
                for item in preview["contributions"]:
                    self.assertTrue(item["label"])
                    self.assertTrue(item["example"])

    def test_widget_guide_uses_only_activity_counts(self):
        guide = (CRATE.parents[1] / "docs/extension-author.md").read_text(encoding="utf-8")
        draft = guide.split("## Design a session widget\n", 1)[1].split("<<'JSON'\n", 1)[1].split("\nJSON", 1)[0]
        package = self.report(author("compose", "-", data=draft.encode()))
        data = json.dumps(package).encode()
        self.assertEqual(self.report(author("draft", "-", data=data)), json.loads(draft))
        preview = self.report(author("review", "-", data=data))["preview"]
        self.assertEqual(preview["features"], ["session.widget/1", "activity.counts/1"])
        self.assertEqual(preview["permissions"], ["activity.counts.render/1"])
        messages, tools = preview["contributions"][0]["example"]["views"]
        self.assertEqual(messages["rows"][0], {"label": "Reply share", "count": 1, "of": 2, "percent": 50.0})
        self.assertEqual(tools["rows"][0], {"label": "Outcomes", "count": 3})

    def test_legacy_planner_can_be_checked_but_cannot_be_authored(self):
        path = CRATE / "examples/studio.json"
        api = self.report(author("describe"))
        self.assertNotIn("studio", api["sdk"]["starters"])
        self.assertNotIn("engine", api["sdk"]["board"])
        self.assertNotIn("studio", api["examples"])
        self.rejected(author("init", "ember.studio", "studio"), "usage")
        self.rejected(author("draft", path), "incompatible", "$.contributes[0].engine")
        manifest = json.loads(path.read_bytes())
        draft = api["examples"]["workflow"]
        draft["contributes"][0]["engine"] = manifest["contributes"][0]["engine"]
        self.rejected(author("compose", "-", data=json.dumps(draft).encode()),
                      "incompatible", "$.contributes[0].engine")
        preview = self.report(author("preview", path))
        self.assertEqual(preview["digest"], FINGERPRINTS[path])
        old = preview["contributions"][0]["engine"]
        manifest["version"] = "1.1.0"
        new = manifest["contributes"][0]["engine"]
        new["strategy"] = "priority:chain,review,rework"
        new["views"] = new["views"][1:]
        report = self.report(author("review", path, "-", data=json.dumps(manifest).encode()))
        contribution = report["preview"]["contributions"][0]
        self.assertEqual(contribution["engine"], new)
        self.assertEqual(contribution["example"]["stageRoles"],
                         [{"stage": "implement", "role": "developer"},
                          {"stage": "verify", "role": "reviewer"}])
        self.assertEqual(report["update"]["engineChanged"], {"old": old, "new": new})
        self.assertNotIn("workflowChanged", report["update"])
        for key in ("permissionsAdded", "permissionsRemoved", "requirementsChanged"):
            self.assertEqual(report["update"][key], [])
        self.assertNotEqual(report["preview"]["digest"], FINGERPRINTS[path])

    def test_engine_diagnostics_hide_private_input(self):
        path = CRATE / "examples/studio.json"
        source = json.loads(path.read_bytes())
        item = source["contributes"][0]
        for bad, code in [(None, "invalid"), (dict(item["engine"], command="private"), "invalid"),
                          (dict(item["engine"], roles=["private"]), "invalid"),
                          (dict(item["engine"], strategy="private"), "invalid"),
                          (dict(item["engine"], api="private"), "incompatible")]:
            item["engine"] = bad
            self.rejected(author("preview", "-", data=json.dumps(source).encode()),
                          code, "$.contributes[0].engine")

    def test_workflow_round_trip_and_review_show_rule_changes_without_new_permissions(self):
        path = CRATE / "examples/workflow.json"
        api = self.report(author("describe"))
        self.assertIn("workflow", api["sdk"]["starters"])
        policy = api["sdk"]["board"]["workflow"]
        self.assertEqual((policy["api"], policy["query"], policy["since"]),
                         ("board.workflow/1", "board.tasks/1", 1))
        draft = self.report(author("draft", path))
        self.assertEqual(draft, api["examples"]["workflow"])
        manifest = self.report(author("compose", "-", data=json.dumps(draft).encode()))
        self.assertEqual(manifest, self.report(author("init", "ember.workflow", "workflow")))
        self.assertEqual(manifest, json.loads(path.read_bytes()))
        original = draft["contributes"][0]["workflow"]
        preview = self.report(author("preview", path))
        route = preview["contributions"][0]["example"]["returnAtFinalStage"]
        self.assertEqual(route, {"from": "verify", "to": "implement", "round": 1,
                                 "nextRound": 2, "escalated": False})
        manifest["version"] = "1.1.0"
        changed = manifest["contributes"][0]["workflow"]
        changed["stages"][1]["onReturn"] = "verify"
        report = self.report(author("review", path, "-", data=json.dumps(manifest).encode()))
        self.assertEqual(report["preview"]["contributions"][0]["workflow"], changed)
        self.assertEqual(report["preview"]["contributions"][0]["example"]["returnAtFinalStage"],
                         dict(route, to="verify"))
        self.assertEqual(report["update"]["workflowChanged"], {"old": original, "new": changed})
        for key in ("permissionsAdded", "permissionsRemoved", "requirementsChanged"):
            self.assertEqual(report["update"][key], [])
        self.assertNotEqual(report["preview"]["digest"], FINGERPRINTS[path])
        changed["maxRounds"] = 1
        preview = self.report(author("preview", "-", data=json.dumps(manifest).encode()))
        self.assertEqual(preview["contributions"][0]["example"]["returnAtFinalStage"],
                         dict(route, to=None, nextRound=1, escalated=True))

    def test_workflow_diagnostics_address_the_contribution_and_do_not_echo_input(self):
        path = CRATE / "examples/workflow.json"
        for command, initial in [("compose", self.report(author("draft", path))),
                                 ("preview", json.loads(path.read_bytes()))]:
            item = initial["contributes"][0]
            for workflow, error in [
                (None, "invalid"),
                (dict(item["workflow"], command="private"), "invalid"),
                (dict(item["workflow"], maxRounds=0), "invalid"),
                (dict(item["workflow"], maxRounds=9), "limit"),
                (dict(item["workflow"], api="private"), "incompatible"),
                (dict(item["workflow"], stages=[dict(id="verify", onReturn="private")]), "invalid"),
            ]:
                item["workflow"] = workflow
                issue = self.rejected(author(command, "-", data=json.dumps(initial).encode()),
                                      error, "$.contributes[0].workflow")
                self.assertIn("onReturn", issue["hint"])

    def test_every_registered_query_has_an_example(self):
        for slot in self.report(check("--contracts")):
            for entry in slot["queries"]:
                query = entry["query"]
                with self.subTest(query=query):
                    item = {"id": "sample", "slot": slot["slot"], "query": query, "scope": "selection"}
                    if query == "activity.groups/1":
                        item["rules"] = {"display": "counts", "groups": [
                            {"id": "tools", "kinds": ["PostToolUse", "PostToolUseFailure"]},
                            {"id": "messages", "kinds": ["UserPromptSubmit", "AgentMessage"]},
                        ]}
                    if query == "activity.counts/1":
                        item["widget"] = {"title": "Replies", "placements": ["tab"], "views": [
                            {"name": "Conversation", "rows": [{"label": "Share", "count": ["AgentMessage"],
                                                               "of": ["UserPromptSubmit", "AgentMessage"]}]}
                        ]}
                    manifest = {
                        "schema": 1, "id": "example.qa", "version": "1.0.0",
                        "requires": {"extensions": 1, "features": [slot["slot"], query]},
                        "contributes": [item], "permissions": [entry["permission"]],
                    }
                    data = json.dumps(manifest).encode()
                    result = self.report(author("preview", "-", data=data))["contributions"][0]
                    self.assertEqual(result["query"], query)
                    self.assertTrue(result["label"])
                    self.assertTrue(result["example"])
                    if "widget" in item:
                        self.assertEqual(result["example"]["views"][0]["rows"][0],
                                         {"label": "Share", "count": 1, "of": 2, "percent": 50.0})
                    if "rules" in item:
                        sample = result["example"]
                        self.assertEqual(sample["display"], "counts")
                        self.assertEqual([g["count"] for g in sample["groups"]], [3, 2])
                        self.assertEqual(sample["ungrouped"], 5)

    def test_diff_orders_numeric_versions_and_compares_permissions_and_slots(self):
        old = {**self.init("overview"), "version": "1.9.0"}
        new = {**self.init("inspector"), "version": "1.10.0"}
        with TemporaryDirectory() as directory:
            path = Path(directory) / "old.json"
            path.write_text(json.dumps(old), encoding="utf-8")
            data = json.dumps(new).encode()
            report = self.report(author("diff", path, "-", data=data))
            self.assertEqual(report["id"], old["id"])
            self.assertEqual(report["old"]["digest"], self.report(check(path))["digest"])
            self.assertEqual(report["new"]["digest"], self.report(check("-", data=data))["digest"])
            self.assertEqual(report["permissionsRemoved"], old["permissions"])
            self.assertEqual(report["permissionsAdded"], new["permissions"])
            self.assertTrue(report["contributionsChanged"])
            self.assertEqual(report["requirementsChanged"], [
                {"slot": "overview.metric/1", "old": 0, "new": None},
                {"slot": "session.inspector/1", "old": None, "new": 2},
            ])
            for result in [author("diff", path, path), author("diff", "-", path, data=data)]:
                issue = self.rejected(result, "version", "$.version")
                self.assertEqual(issue["input"], "new")
            other = json.dumps({**new, "id": "example.private"}).encode()
            self.rejected(author("diff", path, "-", data=other), "invalid", "$.id")
            issue = self.rejected(author("diff", "-", path, data=b"private"), "invalid")
            self.assertEqual(issue["input"], "old")

    def test_newer_minor_is_inspectable_but_fails_compatibility(self):
        new = self.init("inspector")
        with TemporaryDirectory() as directory:
            old = Path(directory) / "old.json"
            old.write_text(json.dumps(new), encoding="utf-8")
            new["version"] = "1.1.0"
            new["requires"]["minimum"] = [{"slot": "session.inspector/1", "minor": 4}]
            data = json.dumps(new).encode()
            preview = self.report(author("preview", "-", data=data), 3)
            self.assertFalse(preview["compatible"])
            diff = self.report(author("diff", old, "-", data=data), 3)
            self.assertEqual(diff["new"]["digest"], preview["digest"])
            self.assertFalse(diff["new"]["compatible"])
            self.assertTrue(diff["old"]["compatible"])
            self.assertEqual(diff["requirementsChanged"], [
                {"slot": "session.inspector/1", "old": 2, "new": 4},
            ])
            self.assertFalse(diff["contributionsChanged"])
            self.assertEqual(diff["permissionsAdded"], [])
            self.assertEqual(diff["permissionsRemoved"], [])
            new["permissions"] = []
            issue = self.rejected(author("diff", old, "-", data=json.dumps(new).encode()),
                                  "permissions", "$.permissions")
            self.assertEqual(issue["input"], "new")

    def test_rule_changes_are_visible_even_with_unchanged_grants(self):
        manifest = self.init("inspector")
        with TemporaryDirectory() as directory:
            path = Path(directory) / "old.json"
            path.write_text(json.dumps(manifest), encoding="utf-8")
            manifest["version"] = "1.1.0"
            manifest["contributes"][0]["rules"]["groups"][1]["kinds"].append("Interrupt")
            data = json.dumps(manifest).encode()
            diff = self.report(author("diff", path, "-", data=data))
            self.assertTrue(diff["contributionsChanged"])
            self.assertNotEqual(diff["old"]["digest"], diff["new"]["digest"])
            for name in ("permissionsAdded", "permissionsRemoved", "requirementsChanged"):
                self.assertEqual(diff[name], [])
            old = self.report(author("preview", path))
            new = self.report(author("preview", "-", data=data))
            counts = [report["contributions"][0]["example"]["groups"][1]["count"]
                      for report in (old, new)]
            self.assertEqual(counts, [1, 2])

    def test_outcome_percentage_raises_only_the_inspector_requirement(self):
        source = CRATE / "examples/tool-outcomes.json"
        manifest = json.loads(source.read_bytes())
        old = source.read_bytes().replace(b"percentage", b"counts").replace(b"1.0.0", b"0.9.0")
        diff = self.report(author("diff", "-", source, data=old))
        self.assertEqual(diff["requirementsChanged"], [
            {"slot": "session.inspector/1", "old": 2, "new": 3},
        ])
        self.assertTrue(diff["new"]["compatible"])
        self.assertEqual(diff["permissionsAdded"], [])
        self.assertEqual(diff["permissionsRemoved"], [])
        counts = self.report(author("preview", "-", data=old))["contributions"][0]["example"]
        self.assertNotIn("failurePercent", counts)
        rules = manifest["contributes"][0]["rules"]
        rules["groups"].reverse()
        rules["groups"][0]["id"] = "custom"
        preview = self.report(author("preview", "-", data=json.dumps(manifest).encode()))
        example = preview["contributions"][0]["example"]
        self.assertEqual(example["failurePercent"], 33.3)
        self.assertEqual(example["ungrouped"], 7)
        self.assertEqual([g["count"] for g in example["groups"]], [1, 2])
        rules["groups"][1]["kinds"].append("PreToolUse")
        issue = self.rejected(author("preview", "-", data=json.dumps(manifest).encode()),
                              "invalid", "$.contributes[0].rules.groups")
        self.assertIn("PostToolUseFailure", issue["hint"])

    def test_missing_and_mistyped_fields_keep_safe_paths(self):
        base = self.init("inspector")
        missing = dict(base)
        del missing["permissions"]
        for manifest, path in [
            (missing, "$.permissions"),
            ({**base, "permissions": ["a", None]}, "$.permissions[1]"),
            ({**base, "requires": {**base["requires"], "features": [False]}}, "$.requires.features[0]"),
            ({**base, "id": None}, "$.id"),
            ({**base, "requires": {**base["requires"], "minimum": None}}, "$.requires.minimum"),
            ({**base, "contributes": [{**base["contributes"][0], "query": ["private"]}]},
             "$.contributes[0].query"),
            ({**base, "contributes": [{**base["contributes"][0], "rules": None}]},
             "$.contributes[0].rules"),
        ]:
            with self.subTest(path=path):
                self.rejected(author("preview", "-", data=json.dumps(manifest).encode()),
                              "invalid", path)

    def test_safe_paths_and_suggestions_for_invalid_declarations(self):
        base = self.init("inspector")
        for field, error, path in [
            ("id", "invalid", "$.id"), ("version", "version", "$.version"),
            ("slot", "incompatible", "$.contributes[0].slot"),
            ("query", "incompatible", "$.contributes[0].query"),
            ("scope", "incompatible", "$.contributes[0].scope"),
            ("rules", "invalid", "$.contributes[0].rules"),
            ("permissions", "permissions", "$.permissions"),
            ("features", "incompatible", "$.requires.features"),
            ("minimum", "invalid", "$.requires.minimum"),
        ]:
            with self.subTest(field=field):
                manifest = json.loads(json.dumps(base))
                item = manifest["contributes"][0]
                if field == "rules":
                    item[field]["groups"][0]["kinds"] = ["private"]
                elif field in item and field != "id":
                    item[field] = "private"
                elif field in ("features", "minimum"):
                    manifest["requires"][field] = ["private"] if field == "features" else []
                else:
                    manifest[field] = ["private"] if field == "permissions" else "private"
                issue = self.rejected(author("preview", "-", data=json.dumps(manifest).encode()),
                                      error, path)
                if field in ("permissions", "features"):
                    expected = base if field == "permissions" else base["requires"]
                    self.assertEqual(issue["expected"], expected[field])

    def test_original_input_limit_syntax_and_reserved_namespaces(self):
        data = json.dumps(self.init("background")).encode()
        self.report(author("preview", "-", data=data.ljust(65536)))
        self.rejected(author("preview", "-", data=data.ljust(65536) + b"\xff"), "limit")
        self.rejected(author("preview", "-", data=b"private\xff"), "invalid")
        for raw in [b'{"schema":1,' + data[1:], b'{"private":1,' + data[1:], b'{"private":']:
            issue = self.rejected(author("preview", "-", data=raw), "invalid")
            self.assertIn("line", issue)
            self.assertIn("column", issue)
        for name in ("studio.qa", "zerus.qa", "review.qa", "private", "private.QA"):
            self.rejected(author("init", name, "overview"), "invalid", "$.id")
            self.rejected(author("preview", "-", data=data.replace(b"example.qa", name.encode())),
                          "invalid", "$.id")

    def test_usage_and_io(self):
        self.assertIn(b"init ID", author("--help").stdout)
        for args in [(), ("diff", "-", "-"), ("init", "example.qa", "private"),
                     ("preview", "private", "extra"), ("preview", "--private"),
                     ("init", "example.qa", "overview", "extra")]:
            self.rejected(author(*args), "usage")
        for path in REMOTE_INPUTS:
            self.rejected(author("preview", path), "usage")
        for path in [CRATE, CRATE / "private"]:
            self.rejected(author("preview", path), "io")


if __name__ == "__main__":
    unittest.main()
