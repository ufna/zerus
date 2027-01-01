"""Use the real control journal and a synthetic local owner. No native sessions."""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import configure
import launch_team as team


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class LocalTeam(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.home = self.root / "team"
        self.work = self.root / "sample project"
        self.cli = self.root / "hgs"
        self.config = self.home / "config.json"
        self.panel = self.home / "panel"
        self.operator = self.home / "operator"
        self.home.mkdir(mode=0o700)
        self.work.mkdir()
        self.cli.write_bytes(b"synthetic executable")
        self.cli.chmod(0o700)
        self.machine = str(uuid.uuid4())
        self.grant = str(uuid.uuid4())
        self.api = dict(api="session.owner/1", maxTargets=16, resultTextBytes=384,
                        operations=["start", "send", "action", "close"])
        self.access = team.control.encode(dict(owner=self.machine, entries=[], next=None))
        self.calls, self.approvals = [], []
        self.interrupt = False
        self.after_read = None
        for stub in (patch.object(subprocess, "run", self.owner),
                     patch.dict(os.environ, {"HGS_TRACKING": "1"})):
            stub.start()
            self.addCleanup(stub.stop)

    def owner(self, argv, *, input, capture_output, timeout):
        self.assertEqual(argv[0], str(self.cli))
        self.assertTrue(capture_output and 0 < timeout <= 30)
        if argv[1] == "--expect-machine":
            self.assertEqual(argv[2:], [self.machine, "version"])
            self.calls.append("version")
            return subprocess.CompletedProcess(argv, 0, b"hgs", b"")
        self.assertEqual(argv[1:3], ["extension", "provider"])
        verb = argv[3]
        self.calls.append(verb)
        if verb == "--describe":
            self.assertEqual((argv[4:], input), ([], b""))
            output = team.control.encode(dict(sessionAuthority=self.api))
        elif verb == "access":
            self.assertEqual(argv[4:], ["--json"])
            self.assertEqual(json.loads(input), {"limit": 1, "after": 2**63 - 1})
            output = self.access
        elif verb == "authorize":
            self.assertEqual(argv[4:], ["--json"])
            request = json.loads(input)
            self.approvals.append(request)
            if self.interrupt:
                raise OSError("Private owner message " + request["key"])
            output = team.control.encode(dict(key=request["key"], grant=self.grant, owner=self.machine))
        else:
            self.fail(verb)
        if self.after_read:
            self.after_read(verb)
        return subprocess.CompletedProcess(argv, 0, output, b"")

    def prepare(self, **options):
        args = dict(parent=self.home, folder=self.work, cli=self.cli, agent="codex", minutes=30, limit=16)
        return team.prepare(**dict(args, **options))

    def program(self, count=3, *, findings=False):
        plan = dict(format="whitewh.team/1", name="Museum", goal="Review the text",
                    members=["Lead", "Writer", "Reviewer"], phases=[
                        dict(name="Review", barrier=True, tasks=[
                            dict(text="Check INTRO.txt", criteria="Report pass or fail",
                                 minutes=10, pipeline="docs", owner=2, deps=[])])])
        path = self.root / "reviewed.py"
        path.write_bytes(configure.render(count, plan=plan if count == 3 else None, findings=findings))
        path.chmod(0o600)
        return path

    def prepared_config(self):
        self.remote = str(uuid.uuid4())
        self.second = self.root / "other work"
        self.second.mkdir()
        self.origin = dict(machine_id=self.remote, name="claude/example/review", fingerprint="a" * 64,
                           **{key: str(uuid.uuid4()) for key in ("launch_id", "session_id", "run_id", "conversation_id")})
        targets = [
            dict(machine=self.machine, slots=[dict(agent="codex", folder=str(self.work), account="primary",
                                                   model="example-model", effort="high")]),
            dict(machine=self.machine, slots=[dict(agent="claude", folder=str(self.second))]),
            dict(machine=self.remote, alias="review-box", slots=[dict(agent="codex", folder="/srv/example")]),
            dict(machine=self.remote, alias="review-box", slots=[dict(agent="claude", folder="/srv/review",
                                                                     existing=self.origin)]),
        ]
        config = dict(cli=str(self.cli), program=str(configure.BASE), project=str(uuid.uuid4()),
                      expires=int(time.time()) + 600, limit=27, per_hour=9, targets=targets)
        path = self.root / "approved settings.json"
        path.touch(mode=0o600)
        path.write_text(json.dumps(config, indent=2) + "\n")
        return path

    def test_choose_one_agent_per_slot_and_preserve_order(self):
        for choices in ((), ("codex",) * 3, ("claude",) * 5, ("codex", "claude", "kimi", "codex")):
            self.assertRaises(team.Refused, self.prepare, agent=choices)
        self.assertEqual(self.calls, [])
        agents = ("codex", "claude", "claude", "codex")
        plan = self.prepare(agent=agents)
        self.assertEqual(team.review(self.home), plan)
        self.assertEqual(self.calls, ["--describe", "access"])
        targets = plan["scope"]["review"]["targets"]
        self.assertEqual([t["slots"][0]["agent"] for t in targets], list(agents))
        saved = team.install(self.home, plan["scopeSha256"])
        self.assertEqual([s["agent"] for s in self.approvals[0]["slots"]], list(agents))
        self.assertEqual(team.verify_active(self.home, saved["generation"]), plan)
        self.assertEqual(self.calls, ["--describe", "access", "version", "--describe", "authorize"])

    def test_import_retains_exact_config_and_public_review_without_owner_contact(self):
        path = self.prepared_config()
        before = path.read_bytes()
        expected = team.control.execute(team.control.parse(
            ["plan", "--operator", str(self.operator), "--config", str(path)]))
        plan = team.import_config(self.home, path, self.cli)
        self.assertEqual(expected, plan)
        self.assertEqual(self.config.read_bytes(), before)
        self.assertEqual(path.read_bytes(), before)
        for name in ("config.json", "setup.json"):
            self.assertEqual(stat.S_IMODE((self.home / name).stat().st_mode), 0o600)
        self.assertNotIn(self.origin["fingerprint"], json.dumps(plan))
        review = plan["scope"]["review"]
        self.assertEqual((review["per_hour"], review["limit"]), (9, 27))
        targets = review["targets"]
        self.assertEqual(targets[0]["slots"][0]["effort"], "high")
        self.assertNotEqual(targets[0]["slots"][0]["expected_directory"],
                            targets[1]["slots"][0]["expected_directory"])
        self.assertNotIn("expected_directory", targets[2]["slots"][0])
        self.assertEqual(targets[3]["slots"][0]["existing"]["originSha256"],
                         team.control.digest(team.control.encode(self.origin)))
        path.write_text("changed outside the private snapshot")
        self.assertEqual(team.review(self.home), plan)
        self.assertFalse(self.operator.exists())
        self.assertEqual(self.calls, [])

    def test_import_rejects_mismatched_executable_unsafe_file_and_invalid_settings(self):
        path = self.prepared_config()
        other = self.root / "bin/hgs"
        other.parent.mkdir()
        other.write_bytes(self.cli.read_bytes())
        other.chmod(0o700)
        link = self.root / "symlink"
        link.symlink_to(path)
        self.assertRaises(team.Refused, team.import_config, self.home, link, self.cli)
        self.assertRaisesRegex(team.Refused, "different_cli", team.import_config, self.home, path, other)
        path.chmod(0o644)
        self.assertRaises(team.Refused, team.import_config, self.home, path, self.cli)
        path.chmod(0o600)
        original = path.read_bytes()
        for change in (original + b" " * team.control.LIMIT, b'{"limit":1,' + original[1:],
                       original.replace(b'"review-box"', b'"-bad-alias"'),
                       original.replace(b'"high"', b'"unknown"'),
                       original.replace(self.origin["fingerprint"].encode(), b"broken"),
                       original.replace(b'"per_hour": 9', b'"per_hour": 28')):
            path.write_bytes(change)
            self.assertRaises(team.Refused, team.import_config, self.home, path, self.cli)
            self.assertEqual(list(self.home.iterdir()), [])
        self.assertEqual(self.calls, [])

    def test_import_drift_blocks_install_even_for_an_unpinned_local_directory(self):
        source = self.prepared_config()
        plan = team.import_config(self.home, source, self.cli)
        for file in (self.config, self.home / "setup.json", self.cli):
            old = file.read_bytes()
            file.write_bytes(old + b" ")
            self.assertRaises(team.Refused, team.install, self.home, plan["scopeSha256"])
            file.write_bytes(old)
        self.second.rename(self.root / "previous")
        self.second.mkdir()
        self.assertRaises(team.Refused, team.review, self.home)
        self.assertRaises(team.Refused, team.install, self.home, plan["scopeSha256"])
        self.assertEqual(self.calls, [])
        self.assertFalse(self.operator.exists())

    def test_import_partial_enrollment_reuses_keys_and_exact_remote_route(self):
        source = self.prepared_config()
        plan = team.import_config(self.home, source, self.cli)
        requests = []

        def owner(machine, alias, args, data=None, *, plain=False):
            self.assertEqual(alias, "review-box" if machine == self.remote else None)
            if args == ["version"]:
                self.assertEqual(machine, self.machine)
                return "hgs"
            if args == ["extension", "provider", "--describe"]:
                return dict(sessionAuthority=dict(self.api, existingSession=True, observedModel=True,
                                                  observedEffort=True))
            self.assertEqual(args, ["extension", "provider", "authorize", "--json"])
            approval = json.loads(data)
            requests.append(approval)
            if len(requests) == 2:
                raise OSError("Uncertain reply")
            return dict(owner=machine, grant=str(uuid.uuid4()), key=approval["key"])

        with patch.object(team.control.session_host._OwnerCLI, "_query", side_effect=owner):
            self.assertRaises(team.Refused, team.install, self.home, plan["scopeSha256"])
            saved = team.status(self.home)
            self.assertEqual(saved["status"], "enrolling")
            self.assertEqual(team.review(self.home), plan)
            self.assertRaises(team.Refused, team.enroll, self.home, str(uuid.uuid4()))
            self.assertEqual(len(requests), 2)
            resumed = team.enroll(self.home, saved["generation"])
            self.assertEqual(resumed["status"], "active")
            self.assertRaises(team.Refused, team.verify_active, self.home, str(uuid.uuid4()))
            self.assertEqual(team.verify_active(self.home, saved["generation"]), plan)
        self.assertEqual(len(requests), 3)
        self.assertEqual(requests[2], requests[1])
        by_machine = {request["owner"]: request for request in requests}
        self.assertEqual(by_machine[self.remote]["slots"][1]["existing"], self.origin)
        self.assertEqual(by_machine[self.machine]["slots"][0]["effort"], "high")
        self.assertEqual(self.calls, [])

    def test_prepare_review_and_consent_are_separate(self):
        before = int(time.time())
        result = self.prepare()
        self.assertEqual(set(result), {"scope", "scopeSha256"})
        self.assertEqual(team.review(self.home), result)
        self.assertEqual(self.calls, ["--describe", "access"])
        self.assertFalse(self.operator.exists())
        self.assertEqual(set(self.home.iterdir()), {self.config, self.panel})
        self.assertEqual(stat.S_IMODE(self.panel.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE(self.config.stat().st_mode), 0o600)
        self.assertEqual(list(self.panel.iterdir()), [])
        scope, digest = result["scope"], result["scopeSha256"]
        self.assertEqual(team.control.digest(team.control.encode(scope)), digest)
        self.assertEqual(scope["operator"], str(self.operator))
        self.assertEqual(scope["program"], str(configure.BASE))
        self.assertEqual(scope["cliSha256"], team.control.digest(self.cli.read_bytes()))
        review = scope["review"]
        self.assertEqual(uuid.UUID(review["project"]).version, 4)
        self.assertTrue(before + 1800 <= review["expires"] <= int(time.time()) + 1800)
        info = self.work.stat()
        slot = dict(agent="codex", folder=str(self.work), expected_directory=[info.st_dev, info.st_ino])
        self.assertEqual(review["targets"], [dict(machine=self.machine, slots=[slot])] * 4)
        self.assertNotIn("resultTextBytes", scope)
        self.assertNotIn("per_hour", review)
        self.assertRaises(team.Refused, self.prepare)
        self.assertRaises(team.Refused, team.install, self.home, "0" * 64)
        self.assertFalse(self.operator.exists())
        self.assertEqual(team.install(self.home, digest)["status"], "active")
        saved = team.status(self.home)
        self.assertEqual((saved["remaining"], saved["scopeSha256"]), (16, digest))
        self.assertNotIn(self.grant, str(saved))
        self.assertEqual(len(self.approvals), 1)
        self.assertEqual(len(self.approvals[0]["slots"]), 4)
        self.assertRaises(team.Refused, team.install, self.home, digest)
        self.assertRaises(team.Refused, team.enroll, self.home)
        self.assertEqual(self.calls, ["--describe", "access", "version", "--describe", "authorize"])

    def test_private_named_three_person_program_and_findings(self):
        program = self.program(findings=True)
        result = self.prepare(program=program, agent="claude", limit=128, minutes=1440)
        scope = result["scope"]
        self.assertEqual(scope["resultTextBytes"], 384)
        self.assertEqual(scope["review"]["sha256"], team.control.digest(program.read_bytes()))
        self.assertNotIn("INTRO.txt", self.config.read_text())
        team.install(self.home, result["scopeSha256"])
        self.assertEqual([s["agent"] for s in self.approvals[0]["slots"]], ["claude"] * 3)

    def test_capacity_and_text_checked_before_owner_access(self):
        self.api["maxTargets"] = 8
        program = self.program(16)
        self.assertRaises(team.Refused, self.prepare, program=program)
        self.api["maxTargets"] = 16
        self.api.pop("resultTextBytes")
        self.assertRaises(team.Refused, self.prepare, program=self.program(findings=True))
        self.api["operations"].remove("start")
        self.assertRaises(team.Refused, self.prepare)
        self.assertEqual(self.calls, ["--describe"] * 3)
        self.api["operations"].append("start")
        scope = self.prepare(program=self.program(16))["scope"]
        self.assertEqual(len(scope["review"]["targets"]), 16)

    def test_discovery_refusals_do_not_create_state_or_echo_owner_data(self):
        for raw in (b'{"owner":"secret"}', b'{"owner":"' + self.machine.encode() + b'","owner":null}',
                    b'{"owner":"00000000-0000-0000-0000-000000000000"}', b"x" * (2**20 + 1)):
            self.access = raw
            with self.assertRaises(team.Refused) as refused:
                self.prepare()
            self.assertNotIn("secret", str(refused.exception))
            self.assertEqual(list(self.home.iterdir()), [])

    def test_check_private_empty_home_and_paths_before_any_call(self):
        link = self.root / "link"
        link.symlink_to(self.home)
        insecure = self.root / "insecure"
        insecure.mkdir()
        insecure.chmod(0o750)
        nested = self.work / "private"
        nested.mkdir(mode=0o700)
        checkout = self.root / "checkout"
        checkout.mkdir()
        (checkout / ".git").touch()
        private = checkout / "private"
        private.mkdir(mode=0o700)
        long = self.root / ("a" * 100)
        long.mkdir(mode=0o700)
        tool = self.work / "hgs"
        tool.write_bytes(b"untrusted")
        tool.chmod(0o700)
        tool_link = self.root / "bin/hgs"
        tool_link.parent.mkdir()
        tool_link.symlink_to(self.cli)
        for path in (link, insecure, nested, private, long, self.root / "absent"):
            self.assertRaises(team.Refused, self.prepare, parent=path)
        for path in (tool, tool_link, Path("hgs")):
            self.assertRaises(team.Refused, self.prepare, cli=path)
        with patch.object(team.control, "KIT", self.root):
            self.assertRaises(team.Refused, self.prepare)
        self.cli.chmod(0o777)
        self.assertRaises(team.Refused, self.prepare)
        self.assertEqual(self.calls, [])
        self.assertEqual(list(self.home.iterdir()), [])

    def test_settings_and_unreviewed_program_are_refused_locally(self):
        for change in (dict(minutes=0), dict(minutes=1441), dict(minutes=True), dict(limit=0),
                       dict(limit=1025), dict(limit=False), dict(agent="kimi")):
            self.assertRaises(team.Refused, self.prepare, **change)
        program = self.program()
        program.chmod(0o644)
        self.assertRaises(team.Refused, self.prepare, program=program)
        program.chmod(0o600)
        program.write_bytes(program.read_bytes() + b"\nraise SystemExit()\n")
        self.assertRaises(team.Refused, self.prepare, program=program)
        with patch.dict(os.environ, {"HGS_TRACKING": "0"}):
            self.assertRaises(team.Refused, self.prepare)
        self.assertEqual(self.calls, [])

    def test_changed_cli_or_preexisting_file_during_discovery(self):
        self.after_read = lambda verb: self.cli.write_bytes(b"replacement")
        self.assertRaises(team.Refused, self.prepare)
        self.assertEqual(self.calls, ["--describe"])
        self.assertEqual(list(self.home.iterdir()), [])
        self.after_read = lambda verb: self.config.write_bytes(b"keep") if verb == "access" else None
        self.assertRaises(team.Refused, self.prepare)
        self.assertEqual(self.config.read_bytes(), b"keep")
        self.assertFalse(self.panel.exists())

    def test_changed_generated_source_rolls_back_unapproved_files(self):
        program = self.program()
        self.after_read = lambda verb: self.program(findings=True) if verb == "access" else None
        self.assertRaises(team.Refused, self.prepare, program=program)
        self.assertEqual(list(self.home.iterdir()), [])

    def test_install_refuses_changed_config_cli_folder_or_program_without_calling_owner(self):
        program = self.program()
        digest = self.prepare(program=program)["scopeSha256"]
        for file, new in ((self.config, team.control.encode(dict(json.loads(self.config.read_bytes()), limit=17))),
                          (self.cli, b"replacement"), (program, configure.render(3))):
            before = file.read_bytes()
            file.write_bytes(new)
            self.assertRaises(team.Refused, team.install, self.home, digest)
            file.write_bytes(before)
        self.work.rename(self.root / "old")
        self.work.mkdir()
        self.assertRaises(team.Refused, team.install, self.home, digest)
        self.assertFalse(self.operator.exists())
        self.assertEqual(self.calls, ["--describe", "access"])

    def test_reopening_does_not_accept_remote_or_customized_slots(self):
        self.prepare()
        data = self.config.read_bytes()
        for change in ("alias", "account", "agent"):
            altered = json.loads(data)
            for target in altered["targets"]:
                if change == "alias":
                    target["alias"] = "remote"
                elif change == "account":
                    target["slots"][0]["account"] = "personal"
                else:
                    target["slots"][0]["agent"] = "claude"
                    break
            self.config.write_bytes(team.control.encode(altered))
            self.assertRaises(team.Refused, team.review, self.home)
        self.assertEqual(self.calls, ["--describe", "access"])

    def test_verify_active_requires_the_original_scope_and_live_generation(self):
        original = self.prepare()
        self.assertRaises(team.Refused, team.verify_active, self.home, str(uuid.uuid4()))
        installed = team.install(self.home, original["scopeSha256"])
        generation = installed["generation"]
        self.assertEqual(team.verify_active(self.home, generation), original)
        self.assertRaises(team.Refused, team.review, self.home)
        for stale in (None, str(uuid.uuid4())):
            self.assertRaises(team.Refused, team.verify_active, self.home, stale)
        before = self.config.read_bytes()
        self.config.write_bytes(team.control.encode(dict(json.loads(before), limit=17)))
        self.assertRaises(team.Refused, team.verify_active, self.home, generation)
        self.config.write_bytes(before)
        with patch.object(time, "time", return_value=installed["expires"] + 1):
            self.assertRaises(team.Refused, team.verify_active, self.home, generation)
        self.assertEqual(self.calls, ["--describe", "access", "version", "--describe", "authorize"])

    def test_verify_active_refuses_advanced_slots_even_with_matching_saved_scope(self):
        self.prepare()
        data = json.loads(self.config.read_bytes())
        for target in data["targets"]:
            target["slots"][0]["account"] = "custom"
        self.config.write_bytes(team.control.encode(data))
        # A private CLI operator can use settings the window does not offer.
        options = ["--operator", str(self.operator), "--config", str(self.config)]
        advanced = team.control.execute(team.control.parse(["plan", *options]))
        installed = team.control.execute(team.control.parse(
            ["install", *options, "--scope", advanced["scopeSha256"]]))
        self.assertEqual(team.status(self.home)["scopeSha256"], advanced["scopeSha256"])
        with self.assertRaisesRegex(team.Refused, "local_defaults_required"):
            team.verify_active(self.home, installed["generation"])
        self.assertEqual(self.calls, ["--describe", "access", "version", "--describe", "authorize"])

    def test_recover_only_same_generation_and_saved_scope_with_original_key(self):
        original = self.prepare()
        self.interrupt = True
        with self.assertRaises(team.Refused) as refused:
            team.install(self.home, original["scopeSha256"])
        self.assertNotIn(self.approvals[0]["key"], str(refused.exception))
        self.interrupt = False
        saved = team.status(self.home)
        self.assertEqual(saved["status"], "enrolling")
        self.assertRaises(team.Refused, team.verify_active, self.home, saved["generation"])
        self.assertEqual(team.review(self.home), original)
        self.assertRaises(team.Refused, team.enroll, self.home, str(uuid.uuid4()))
        before = self.config.read_bytes()
        self.config.write_bytes(team.control.encode(dict(json.loads(before), limit=17)))
        self.assertRaises(team.Refused, team.review, self.home)
        self.assertRaises(team.Refused, team.enroll, self.home, saved["generation"])
        self.assertEqual(self.calls, ["--describe", "access", "version", "--describe", "authorize"])
        self.config.write_bytes(before)
        result = team.enroll(self.home, saved["generation"])
        self.assertEqual((result["status"], result["generation"]), ("active", saved["generation"]))
        self.assertEqual(len(self.approvals), 2)
        self.assertEqual(self.approvals[0], self.approvals[1])
        self.assertEqual(self.calls[-3:], ["version", "--describe", "authorize"])
