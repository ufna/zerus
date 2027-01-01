"""Use disposable local repositories, private configuration and a scripted owner."""

from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import checkouts
from checkouts import control, git, integration
import configure
from provider_build import fixture


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Checkouts(unittest.TestCase):
    def setUp(self):
        project = fixture()
        self.addCleanup(project.__exit__, None, None, None)
        self.repo = project.__enter__().checkout
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        home = self.home = Path(temp.name).resolve()
        self.operator, self.config, self.spec = home / "operator", home / "config.json", home / "spec.json"
        self.spec.touch(mode=0o600)
        self.root = home / "worktrees"
        self.root.mkdir(mode=0o700)
        self.worker = self.root / "sample-slot-2-task-5"
        self.base = "refs/heads/base"
        self.head = integration.tracked(self.repo, self.base)
        self.data = dict(repo=str(self.repo), base=self.base, head=self.head, root=str(self.root), batch="sample",
                         project=str(uuid.uuid4()), machine=str(uuid.uuid4()), program=str(configure.BASE),
                         cli="/usr/bin/false", expires=int(time.time()) + 600, limit=32, per_hour=16,
                         slots=[dict(agent="codex"), dict(agent="codex", task=5, model="model-a"),
                                dict(agent="claude", task=3, account="fixture"), dict(agent="codex")])
        self.spec.write_bytes(control.encode(self.data))
        self.args = list(map(str, ["--spec", self.spec, "--config", self.config, "--operator", self.operator]))
        self.calls = []
        fake = patch.object(control.session_host.Host, "_run", self.owner)
        fake.start()
        self.addCleanup(fake.stop)

    def owner(self, argv, stdin):
        self.assertEqual(argv[0], "/usr/bin/false")
        self.calls.append(argv[-1] if stdin is None else argv[3])
        if argv[1:] == ["--expect-machine", self.data["machine"], "version"]:
            return b"hgs"
        if argv[1:] == ["extension", "provider", "--describe"]:
            return control.encode(dict(sessionAuthority=dict(api="session.owner/1", maxTargets=16,
                                                              observedModel=True, observedEffort=True)))
        self.assertEqual(argv[1:], ["extension", "provider", "authorize", "--json"])
        grant = json.loads(stdin)
        slots = [target["slots"][0] for target in json.loads(self.config.read_bytes())["targets"]]
        self.assertEqual([{k: v for k, v in slot.items() if k not in ("target", "slot")} for slot in grant["slots"]],
                         slots)
        self.assertEqual((grant["limit"], grant["per_hour"]), (32, 16))
        return control.encode(dict(owner=self.data["machine"], key=grant["key"], grant=str(uuid.uuid4())))

    def call(self, action, scope=None, *, fail=False):
        args = [action, *self.args]
        if scope is not None:
            args.extend(["--scope", scope])
        stdout, stderr = io.StringIO(), io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            code = checkouts.main(args)
        self.assertEqual(code, 2 if fail else 0, stderr.getvalue())
        if fail:
            self.assertFalse(stdout.getvalue())
            self.assertNotIn(str(self.home), stderr.getvalue())
            self.assertNotIn(str(self.repo), stderr.getvalue())
            return json.loads(stderr.getvalue())["error"]
        self.assertFalse(stderr.getvalue())
        self.assertLessEqual(len(stdout.getvalue()), control.LIMIT + 1)
        return json.loads(stdout.getvalue())

    def create(self):
        return self.call("create", self.call("plan")["scopeSha256"])["controlScopeSha256"]

    def test_selected_model_refuses_an_older_owner_before_contact(self):
        approval = self.create()
        original = self.owner

        def older(argv, stdin):
            if argv[-1] == "--describe":
                return control.encode(dict(sessionAuthority=dict(api="session.owner/1", maxTargets=16)))
            return original(argv, stdin)

        with patch.object(control.session_host.Host, "_run", side_effect=older):
            self.assertEqual(self.call("install", approval, fail=True), "owner_settings_unsupported")
        self.assertNotIn("authorize", self.calls)

    def test_worktree_install_keeps_effort_on_the_requested_account_and_model(self):
        self.data["slots"][1].update(account="writer", effort="high")
        self.spec.write_bytes(control.encode(self.data))
        self.assertEqual(self.call("install", self.create())["status"], "active")
        slots = [target["slots"][0] for target in json.loads(self.config.read_bytes())["targets"]]
        self.assertEqual([s.get("effort") for s in slots], [None, "high", None, None])

    def mixed(self):
        git(self.repo, "switch", "base")
        self.data["slots"][0]["placement"] = "shared"
        self.data["slots"][1]["placement"] = "worktree"
        self.data["slots"][3]["placement"] = "read_only"
        self.spec.write_bytes(control.encode(self.data))

    def test_mixed_placement_review_preserves_local_data_and_installs_only_after_second_review(self):
        self.mixed()
        self.repo.chmod(0o755)
        tracked = self.repo / "sum.c"
        tracked.write_text("staged change")
        git(self.repo, "add", "sum.c")
        tracked.write_text("working change")
        (self.repo / ".gitignore").write_text("/ignored\n")
        (self.repo / "ignored").write_text("outside the commit")
        (self.repo / "untracked").write_text("local notes")
        (self.repo / "link").symlink_to(self.home)
        index = Path(git(self.repo, "rev-parse", "--path-format=absolute", "--git-path", "index").decode().strip())
        files = [tracked, index, self.repo / ".gitignore", self.repo / "ignored", self.repo / "untracked"]
        before = [(file.read_bytes(), file.stat().st_ctime_ns) for file in files]
        plan = self.call("plan")
        scope = plan["scope"]
        self.assertIn("advisory only", scope["shared"]["notice"])
        self.assertIn("ignored", scope["shared"]["notice"])
        self.assertNotIn("local notes", str(scope))
        pin = [self.repo.stat().st_dev, self.repo.stat().st_ino]
        self.assertEqual(scope["shared"]["pin"]["directory"], pin)
        areas = scope["areas"]
        self.assertEqual([a["placement"] for a in areas], ["shared", "worktree", "worktree", "read_only"])
        self.assertEqual([a["branch"] for a in areas],
                         [self.base, "refs/heads/whitewh/sample-slot-2-task-5",
                          "refs/heads/whitewh/sample-slot-3-task-3", self.base])
        self.assertFalse(list(self.root.iterdir()) or self.config.exists())
        receipt = self.call("create", plan["scopeSha256"])
        self.assertEqual(receipt, self.call("status"))
        self.assertEqual(sorted(p.name for p in self.root.iterdir() if p.is_dir()),
                         ["sample-slot-2-task-5", "sample-slot-3-task-3"])
        refs = git(self.repo, "for-each-ref", "--format=%(refname)", "refs/heads/whitewh")
        self.assertEqual(refs.decode().splitlines(), [a["branch"] for a in areas[1:3]])
        slots = [target["slots"][0] for target in json.loads(self.config.read_bytes())["targets"]]
        self.assertEqual([s["folder"] for s in slots], list(map(str, [
            self.repo, self.worker, self.root / "sample-slot-3-task-3", self.repo])))
        self.assertEqual(slots[0]["expected_directory"], pin)
        self.assertEqual(slots[3]["expected_directory"], pin)
        self.assertTrue(all("placement" not in s and "task" not in s for s in slots))
        self.assertEqual((self.worker / "sum.c").read_bytes(), git(self.repo, "show", self.head + ":sum.c"))
        self.call("install", plan["scopeSha256"], fail=True)
        self.assertFalse(self.calls or self.operator.exists())
        self.assertEqual(self.call("install", receipt["controlScopeSha256"])["status"], "active")
        self.assertEqual(self.calls, ["version", "--describe", "authorize"])
        self.assertEqual(self.repo.stat().st_mode & 0o777, 0o755)
        self.assertEqual([(file.read_bytes(), file.stat().st_ctime_ns) for file in files], before)
        self.assertEqual((self.repo / "link").readlink(), self.home)

    def test_shared_slots_bind_the_exact_current_branch_and_head_before_writes_and_install(self):
        self.mixed()
        plan = self.call("plan")["scopeSha256"]
        git(self.repo, "switch", "-c", "same-head")
        self.call("create", plan, fail=True)
        git(self.repo, "switch", "--detach", self.head)
        self.call("create", plan, fail=True)
        self.assertFalse(list(self.root.iterdir()) or self.config.exists())
        git(self.repo, "switch", "base")
        digest = self.call("create", plan)["controlScopeSha256"]
        git(self.repo, "switch", "same-head")
        self.call("status", fail=True)
        self.call("install", digest, fail=True)
        git(self.repo, "switch", "base")
        git(self.repo, "update-ref", self.base, "refs/heads/candidate", self.head)
        self.assertEqual(self.call("install", digest, fail=True), "changed_base")
        self.assertFalse(self.calls or self.operator.exists())

    def test_shared_branch_duplicate_refuses_install_even_if_head_is_unchanged(self):
        self.mixed()
        digest = self.create()
        other = self.home / "other"
        git(self.repo, "worktree", "add", "--detach", str(other), self.head)
        git(other, "symbolic-ref", "HEAD", self.base)
        self.assertEqual(self.call("install", digest, fail=True), "need_shared_base")
        self.assertFalse(self.operator.exists() or self.calls)

    def test_shared_source_directory_swap_retaining_git_marker_stops_install(self):
        self.mixed()
        self.reject_swap(self.create(), "changed_area_record")

    def test_all_shared_primary_checkout_needs_no_new_branch_and_refuses_a_directory_swap(self):
        self.repo = self.repo.with_name("project")
        self.base = "refs/heads/candidate"
        self.head = integration.tracked(self.repo, self.base)
        self.data.update(repo=str(self.repo), base=self.base, head=self.head,
                         slots=[dict(agent="codex", placement="shared") for _ in range(4)])
        self.spec.write_bytes(control.encode(self.data))
        refs = git(self.repo, "show-ref")
        with patch.object(integration, "area", side_effect=AssertionError):
            digest = self.create()
            self.assertEqual(self.call("status")["controlScopeSha256"], digest)
        self.assertEqual(refs, git(self.repo, "show-ref"))
        self.assertEqual(sorted(p.name for p in self.root.iterdir()), [".whitewh-sample.batch", ".whitewh-sample.ready"])
        self.reject_swap(digest, "changed_batch_record")

    def reject_swap(self, digest, failure):
        saved = self.repo.with_name("previous")
        self.repo.rename(saved)
        self.repo.mkdir()
        for path in saved.iterdir():
            path.rename(self.repo / path.name)
        self.assertEqual(git(self.repo, "symbolic-ref", "HEAD").decode().strip(), self.base)
        self.assertEqual(self.call("install", digest, fail=True), failure)
        self.assertFalse(self.calls or self.operator.exists())

    def test_mixed_placement_is_explicit_and_never_reserves_a_shared_task_branch(self):
        self.mixed()
        plan = self.call("plan")["scopeSha256"]
        for placement in ("read_only", "shared", "private", None, True, 1, [], {}):
            spec = deepcopy(self.data)
            spec["slots"][1]["placement"] = placement
            self.spec.write_bytes(control.encode(spec))
            self.call("plan", fail=True)
        self.data["slots"][3]["placement"] = "shared"
        self.spec.write_bytes(control.encode(self.data))
        self.assertEqual(self.call("create", plan, fail=True), "different_proposal")
        self.assertFalse(list(self.root.iterdir()) or self.config.exists() or self.calls)

    def test_isolated_script_to_control_install_preserves_dirty_source(self):
        def cli(action, *extra):
            args = [sys.executable, "-IB", checkouts.__file__, action, *self.args, *extra]
            return json.loads(subprocess.check_output(args, timeout=30))

        file = self.repo / "sum.c"
        file.write_text("staged")
        git(self.repo, "add", "sum.c")
        file.write_text("working")
        (self.repo / "private").write_text("untracked")
        refs = git(self.repo, "show-ref")
        self.assertEqual(cli("status"), {"status": "missing"})
        plan = cli("plan")
        self.assertNotIn("shared", plan["scope"])
        self.assertTrue(all(set(area) == {"branch", "scopeSha256", "slot", "task"}
                            for area in plan["scope"]["areas"]))
        self.assertEqual(list(self.root.iterdir()), [])
        self.assertEqual(git(self.repo, "show-ref"), refs)
        self.assertFalse(self.config.exists())
        receipt = cli("create", "--scope", plan["scopeSha256"])
        self.assertEqual(receipt, cli("status"))
        self.assertFalse(self.operator.exists())
        self.assertFalse(self.calls)
        self.assertEqual(self.config.stat().st_mode & 0o777, 0o600)
        generated = json.loads(self.config.read_bytes())
        self.assertEqual([area["task"] for area in plan["scope"]["areas"]], [None, 5, 3, None])
        for area, target in zip(plan["scope"]["areas"], generated["targets"], strict=True):
            slot = target["slots"][0]
            path = Path(slot["folder"])
            self.assertEqual(git(path, "symbolic-ref", "HEAD").strip().decode(), area["branch"])
            self.assertEqual(git(path, "rev-parse", "HEAD").strip().decode(), self.head)
            self.assertEqual(slot["expected_directory"], [path.stat().st_dev, path.stat().st_ino])
            self.assertFalse((path / "private").exists())
        self.assertEqual(git(self.repo, "show", ":sum.c"), b"staged")
        self.assertEqual(file.read_text(), "working")
        self.assertEqual((self.repo / "private").read_text(), "untracked")
        control_plan = control.execute(control.parse(["plan", "--operator", str(self.operator),
                                                       "--config", str(self.config)]))
        digest = receipt["controlScopeSha256"]
        self.assertEqual(control_plan["scopeSha256"], digest)
        self.call("install", plan["scopeSha256"], fail=True)
        self.assertFalse(self.calls)
        self.assertEqual(self.call("install", digest)["status"], "active")
        self.call("install", digest, fail=True)
        self.assertEqual(self.calls, ["version", "--describe", "authorize"])

    def test_every_destination_and_the_pinned_base_are_reviewed_before_setup(self):
        pin = self.call("plan")["scopeSha256"]
        self.call("create", "0" * 64, fail=True)
        other = self.root / "sample-slot-4"
        other.symlink_to(self.repo)
        self.call("create", pin, fail=True)
        self.assertEqual(list(self.root.iterdir()), [other])
        other.unlink()
        git(self.repo, "branch", "whitewh/sample-slot-4", "HEAD")
        self.call("create", pin, fail=True)
        self.assertEqual(list(self.root.iterdir()), [])
        git(self.repo, "update-ref", self.base, "HEAD")
        self.assertEqual(self.call("create", pin, fail=True), "changed_base")
        self.assertFalse(self.config.exists())

    def test_no_replay_after_a_partial_setup(self):
        pin = self.call("plan")["scopeSha256"]
        original = integration.area
        writes = []

        def interrupt(repo, base, root, key, *, create=None):
            if create:
                writes.append(key)
                if len(writes) == 2:
                    raise OSError("interrupt")
            return original(repo, base, root, key, create=create)

        with patch.object(integration, "area", interrupt):
            self.assertEqual(self.call("create", pin, fail=True), "inspect_batch_no_retry")
            self.assertEqual(self.call("status"), {"status": "unconfirmed"})
            self.assertEqual(self.call("create", pin, fail=True), "batch_reserved")
            self.call("install", pin, fail=True)
        self.assertEqual(writes, ["sample-slot-1", "sample-slot-2-task-5"])
        self.assertTrue((self.root / writes[0] / "sum.c").exists())
        self.assertFalse(self.config.exists() or self.calls)

    def test_replaced_directory_even_with_the_original_contents_stops_install(self):
        pin = self.create()
        saved = self.home / "saved"
        self.worker.rename(saved)
        self.worker.mkdir(mode=0o700)
        for file in saved.iterdir():
            file.rename(self.worker / file.name)
        self.call("install", pin, fail=True)
        self.assertFalse(self.operator.exists() or self.calls)

    def test_moved_branch_dirty_file_or_changed_config_stops_install(self):
        pin = self.create()
        branch = git(self.worker, "symbolic-ref", "HEAD").decode().strip()
        content = (self.worker / "sum.c").read_bytes()
        (self.worker / "sum.c").write_text("edited")
        self.call("install", pin, fail=True)
        (self.worker / "sum.c").write_bytes(content)
        original = self.config.read_bytes()
        self.config.write_bytes(original + b"\n")
        self.call("install", pin, fail=True)
        self.config.write_bytes(original)
        git(self.repo, "update-ref", branch, "HEAD", self.head)
        self.call("install", pin, fail=True)
        self.assertFalse(self.operator.exists() or self.calls)
        self.assertEqual((self.worker / "sum.c").read_bytes(), content)

    def test_batch_and_prepared_scope_must_still_match_exactly(self):
        digest = self.create()
        git(self.repo, "branch", "same-head", self.head)
        changed = dict(self.data, base="refs/heads/same-head")
        for path, replacement in (
            (self.spec, control.encode(changed)),
            (self.spec, self.spec.read_bytes() + b"\n"),
            (self.root / ".whitewh-sample.batch", b"{}"),
            (self.root / ".whitewh-sample-slot-1", b"{}"),
            (self.root / ".whitewh-sample.ready", b"{}"),
        ):
            with self.subTest(path=path):
                original = path.read_bytes()
                path.write_bytes(replacement)
                self.call("status", fail=True)
                self.call("install", digest, fail=True)
                path.write_bytes(original)
        self.assertEqual(self.call("status")["controlScopeSha256"], digest)
        self.operator.mkdir(mode=0o700)
        self.assertEqual(self.call("install", digest, fail=True), "occupied_path")
        self.assertFalse(list(self.operator.iterdir()) or self.calls)

    def test_extra_files_staged_edits_and_branch_sharing_block_install(self):
        digest = self.create()
        extra = self.worker / "extra"
        extra.write_bytes(b"keep")
        self.call("install", digest, fail=True)
        self.assertEqual(extra.read_bytes(), b"keep")
        extra.unlink()
        git(self.worker, "read-tree", "refs/heads/candidate")
        staged = git(self.worker, "ls-files", "--stage")
        self.assertEqual(self.call("install", digest, fail=True), "changed_index")
        self.assertEqual(git(self.worker, "ls-files", "--stage"), staged)
        git(self.worker, "read-tree", self.head)
        other = self.home / "other"
        git(self.repo, "worktree", "add", "--detach", str(other), self.head)
        git(other, "symbolic-ref", "HEAD", git(self.worker, "symbolic-ref", "HEAD").decode().strip())
        self.assertEqual(self.call("install", digest, fail=True), "occupied_area")
        self.assertFalse(self.operator.exists() or self.calls)

    def test_occupied_branch_namespace_and_reserved_config_refused_before_writes(self):
        pin = self.call("plan")["scopeSha256"]
        self.args[3] = str(self.home / ".git")
        self.call("plan", fail=True)
        self.args[3] = str(self.config)
        git(self.repo, "branch", "whitewh", "HEAD")
        self.assertEqual(self.call("create", pin, fail=True), "occupied_area")
        self.assertFalse(list(self.root.iterdir()) or self.config.exists() or self.calls)

    def test_invalid_or_unapproved_slot_inputs_have_no_effects(self):
        pin = self.call("plan")["scopeSha256"]
        for change in (dict(task=3), dict(task=True), dict(task=65), dict(existing={}), dict(folder="/tmp"),
                       dict(alias="remote"), dict(agent="invalid"), dict(account="other")):
            spec = deepcopy(self.data)
            spec["slots"][1].update(change)
            self.spec.write_bytes(control.encode(spec))
            self.call("create", pin, fail=True)
        self.assertFalse(self.calls or self.config.exists() or list(self.root.iterdir()))

    def test_generated_program_target_count(self):
        code = self.home / "generated.py"
        code.touch(mode=0o600)
        code.write_bytes(configure.render(16))
        self.data["program"] = str(code)
        self.spec.write_bytes(control.encode(self.data))
        self.assertEqual(self.call("plan", fail=True), "wrong_program_or_count")
        self.data["slots"] += [dict(agent="codex") for _ in range(12)]
        self.spec.write_bytes(control.encode(self.data))
        self.assertEqual(len(self.call("plan")["scope"]["areas"]), 16)
        self.assertFalse(list(self.root.iterdir()))
