"""Real working file transfers. Owner grants are scripted. SSH is strictly opt-in."""

import base64
import io
import json
import os
from pathlib import Path
import secrets
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import control
import sync
import sync_peer as peer
import workspace


SOURCE = "Content/level.bin"
DESTINATION = "Inbox/level.bin"
PAYLOAD = bytes(range(256)) * 8193


def ident():
    return str(uuid.uuid4())


def install(root, local, remote, alias):
    """Use real operator bindings and generation with two synthetic owners."""
    machine, other = ident(), ident()
    config, operator = root / "config", root / "operator"
    target = dict(machine=machine, slots=[dict(agent="codex", folder=str(local))])
    destination = dict(machine=other, alias=alias, slots=[dict(agent="codex", folder=remote["repo"],
                                                              expected_directory=remote["expected_directory"])])
    expires = int(time.time()) + 900
    data = dict(cli="/usr/bin/false", program=str(control.BASE), project=ident(), expires=expires,
                limit=32, targets=[target, destination, target, target])
    config.touch(mode=0o600)
    config.write_bytes(control.encode(data))
    scope, review = control.proposal(operator, str(config))

    def owner(machine, alias, args, data=None, *, plain=False):
        if args == ["version"]:
            return "hgs"
        if args[2] == "--describe":
            return dict(sessionAuthority=dict(api="session.owner/1"))
        if args[2] == "authorize":
            return dict(owner=machine, grant=ident(), key=json.loads(data)["key"])
        raise AssertionError("Unexpected session action")

    with patch.object(control.session_host.Host, "_query", side_effect=owner):
        installed = control.install(operator, scope, review["scopeSha256"])
    return operator, ["--generation", installed["generation"], "--machine", other, "--expires", str(expires)]


def project(root):
    repo = root / "game"
    repo.mkdir()
    workspace.git(repo, "init", "--template=", "-b", "base")
    workspace.git(repo, "config", "user.name", "Fixture")
    workspace.git(repo, "config", "user.email", "fixture@example.invalid")
    (repo / SOURCE).parent.mkdir()
    (repo / SOURCE).write_bytes(b"original")
    (repo / "Inbox").mkdir()
    (repo / "Inbox/deleted").write_bytes(b"committed")
    workspace.git(repo, "add", ".")
    workspace.git(repo, "commit", "-m", "Level")
    (repo / SOURCE).write_bytes(PAYLOAD)
    return repo, peer.checkout(repo)["head"]


def prepare(script, remote, store, identity, head, request, upload=True):
    args = ["prepare", "--repo", remote, "--store", store, "--head", head, "--request", request, *identity]
    if upload:
        args += ["--create", DESTINATION, "--bytes", len(PAYLOAD), "--sha256", control.digest(PAYLOAD)]
    else:
        args += ["--read", DESTINATION]
    return ["/usr/bin/python3", "-IB", str(script), *map(str, args)]


def inputs(script, store, operator, head, request, upload=True):
    args = ["--operator", str(operator), "--request", request, "--store", str(store), "--peer", str(script),
            "--head", head]
    if upload:
        return args + ["--from-slot", "1", "--to-slot", "2", "--source", SOURCE, "--destination", DESTINATION]
    return args + ["--from-slot", "2", "--to-slot", "1", "--source", DESTINATION, "--destination", "Inbox/back"]


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class WorkingFiles(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.local, self.head = project(self.root)
        self.remote, self.store = self.root / "other", self.root / "store"
        shutil.copytree(self.local, self.remote)
        self.destination = self.remote / DESTINATION
        self.request = secrets.token_hex(16)
        operator, self.identity = install(self.root, self.local, peer.checkout(self.remote), "other")
        self.host = control.session_host.Host(operator, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        self.offer = json.loads(subprocess.check_output(prepare(peer.__file__, self.remote, self.store,
                                                              self.identity, self.head, self.request), timeout=15))
        self.args = inputs(peer.__file__, self.store, operator, self.head, self.request)
        self.argv = sync._argv
        fake = patch.object(sync, "_argv", side_effect=lambda r: [sys.executable, "-IB", r["script"],
                                                                  "serve", "--store", r["store"]])
        self.channel = fake.start()
        self.addCleanup(fake.stop)

    def plan(self, args=None):
        planned = sync.exchange(self.host, sync.parse(["plan", *(args or self.args)]))
        self.assertEqual(control.digest(control.encode(planned["scope"])), planned["scopeSha256"])
        return planned["scopeSha256"]

    def send(self, approved, args=None):
        return sync.exchange(self.host, sync.parse(["send", *(args or self.args), "--scope", approved]))

    def test_roundtrip_exclusive_and_durable(self):
        approved = self.plan()
        self.assertFalse(self.destination.exists())
        self.assertFalse((self.store / "intent").exists())
        self.assertEqual(sync.status(self.host, self.request)["status"], "missing")
        result = self.send(approved)
        self.assertEqual(result["status"], "created")
        self.assertEqual(result["receipt"]["sha256"], control.digest(PAYLOAD))
        self.assertEqual(self.destination.read_bytes(), PAYLOAD)
        self.assertEqual(self.destination.stat().st_mode & 0o777, 0o600)
        self.destination.write_bytes(b"editor")
        self.channel.reset_mock()
        self.assertEqual(sync.status(self.host, self.request, recover=True), result)
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.send(approved)
        self.channel.assert_not_called()
        self.assertEqual(self.destination.read_bytes(), b"editor")
        self.destination.write_bytes(PAYLOAD)
        self.request = secrets.token_hex(16)
        store = self.root / "return"
        subprocess.check_output(prepare(peer.__file__, self.remote, store, self.identity, self.head, self.request,
                                        False), timeout=15)
        self.args = inputs(peer.__file__, store, self.host.root, self.head, self.request, False)
        result = self.send(self.plan())
        self.assertEqual((self.local / "Inbox/back").read_bytes(), PAYLOAD)
        self.assertEqual(sync.status(self.host, self.request), result)
        self.assertEqual((self.local / SOURCE).read_bytes(), PAYLOAD)

    def test_recover_lost_response_and_refuse_forged_receipt(self):
        approved = self.plan()
        with patch.object(sync, "_settle", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.send(approved)
        self.assertEqual(sync.status(self.host, self.request)["status"], "unknown")
        self.destination.unlink()
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.send(approved)
        for name in ("receipt", "intent"):
            (self.store / name).write_bytes(control.encode(peer.receipt(self.offer, "1" * 64)))
        with self.assertRaisesRegex(control.Refused, "wrong_receipt"):
            sync.status(self.host, self.request, recover=True)
        for name in ("receipt", "intent"):
            (self.store / name).write_bytes(control.encode(peer.receipt(self.offer, approved)))
        self.assertEqual(sync.status(self.host, self.request, recover=True)["status"], "created")
        self.assertFalse(self.destination.exists())

    def test_reserved_failure_is_never_replayed_or_inferred_from_matching_bytes(self):
        approved = self.plan()
        with patch.object(peer, "transmit", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.send(approved)
        self.assertFalse(self.destination.exists())
        self.destination.write_bytes(PAYLOAD)
        self.assertEqual(sync.status(self.host, self.request, recover=True)["status"], "unknown")
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.send(approved)
        self.assertEqual(sync.status(self.host, self.request)["status"], "unknown")

    def test_revalidate_both_directories_bytes_and_generation(self):
        approved = self.plan()
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.send("0" * 64)
        source = self.local / SOURCE
        source.unlink()
        source.write_bytes(PAYLOAD)
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.send(approved)
        source.write_bytes(b"changed")
        with self.assertRaisesRegex(control.Refused, "wrong_content"):
            self.plan()
        source.write_bytes(PAYLOAD)
        self.destination.write_bytes(b"editor")
        with self.assertRaises(control.Refused):
            self.plan()
        self.assertEqual(self.destination.read_bytes(), b"editor")
        self.destination.unlink()
        for key, value in (("generation", ident()), ("machine", ident()), ("request", secrets.token_hex(16)),
                           ("expires", 1), ("runtime", "0" * 64)):
            with self.subTest(key=key):
                (self.store / "offer").write_bytes(control.encode(dict(self.offer, **{key: value})))
                with self.assertRaises(control.Refused):
                    self.plan()
        (self.store / "offer").write_bytes(control.encode(self.offer))
        self.destination.parent.rename(self.root / "saved")
        self.destination.parent.mkdir()
        with self.assertRaises(control.Refused):
            self.plan()
        self.assertEqual(sync.status(self.host, self.request)["status"], "missing")
        self.local.rename(self.root / "first")
        shutil.copytree(self.root / "first", self.local)
        with self.assertRaisesRegex(control.Refused, "wrong_working_folder"):
            self.plan()

    def test_revocation_before_reservation_and_before_publish(self):
        approved = self.plan()
        original = peer.transmit

        def revoke(*args):
            original(*args)
            with self.host.db:
                self.host.db.execute("UPDATE installation SET state='closing'")

        with patch.object(peer, "transmit", side_effect=revoke), self.assertRaisesRegex(control.Refused, "inactive"):
            self.send(approved)
        self.assertFalse(self.destination.exists())
        self.channel.reset_mock()
        with self.assertRaisesRegex(control.Refused, "inactive"):
            self.plan()
        self.channel.assert_not_called()

    def test_edit_during_upload_stops_publication(self):
        approved = self.plan()
        original = peer.transmit

        def change(*args):
            original(*args)
            (self.local / SOURCE).write_bytes(b"new edits")

        with patch.object(peer, "transmit", side_effect=change), self.assertRaisesRegex(control.Refused, "changed_source"):
            self.send(approved)
        self.assertFalse(self.destination.exists())
        self.assertEqual(sync.status(self.host, self.request, recover=True)["status"], "unknown")

    def test_scope_and_path_limits(self):
        for path in ("../escape", ".git/config", "a/.Git/config", "./Content", "/tmp/file", "file\n", "a//b"):
            with self.subTest(path=path), self.assertRaises(control.Refused):
                peer.validate_path(path)
        tracked = self.local / "Inbox/deleted"
        tracked.unlink()
        with self.assertRaisesRegex(control.Refused, "tracked_destination"):
            peer.inspect(self.local, "Inbox/deleted", "create")
        workspace.git(self.local, "add", "Inbox/deleted")
        with self.assertRaisesRegex(control.Refused, "tracked_destination"):
            peer.inspect(self.local, "Inbox/DELETED", "create")
        (self.local / "Inbox/new").touch()
        workspace.git(self.local, "add", "Inbox/new")
        (self.local / "Inbox/new").unlink()
        with self.assertRaisesRegex(control.Refused, "tracked_destination"):
            peer.inspect(self.local, "Inbox/new", "create")
        for entry in ("link", "hard", "pipe", "large"):
            path = self.local / entry
            if entry == "link":
                path.symlink_to(self.remote)
            elif entry == "hard":
                os.link(self.local / SOURCE, path)
            elif entry == "pipe":
                os.mkfifo(path)
            else:
                with path.open("wb") as stream:
                    stream.truncate(peer.LIMIT + 1)
            with self.subTest(entry=entry), self.assertRaises((workspace.ReviewError, control.Refused, OSError)):
                peer.inspect(self.local, entry + "/Inbox/level.bin" if entry == "link" else entry,
                             "create" if entry == "link" else "read")

    def test_directory_moved_during_final_git_check_never_receives_the_file(self):
        git = workspace.git
        archive = self.remote / "Archive"

        def move(repo, *args):
            result = git(repo, *args)
            if args[0] == "ls-files":
                self.destination.parent.rename(archive)
                self.destination.parent.mkdir()
            return result

        with patch.object(workspace, "git", side_effect=move), self.assertRaisesRegex(control.Refused, "changed_parent"):
            with peer.receive(io.BytesIO(PAYLOAD), self.offer["area"], self.offer["content"]):
                pass
        self.assertEqual(list(self.destination.parent.iterdir()), [])
        self.assertEqual(list(archive.iterdir()), [archive / "deleted"])

    def test_staged_deletion_or_busy_index_during_final_check_prevents_publication(self):
        git = workspace.git
        linked = self.root / "linked"
        git(self.remote, "worktree", "add", "--detach", str(linked), self.head)

        def stage(repo, *args):
            result = git(repo, *args)
            if args[0] == "ls-files":
                (repo / DESTINATION).write_bytes(b"editor")
                git(repo, "add", DESTINATION)
                (repo / DESTINATION).unlink()
            return result

        for repo in (self.remote, linked):
            with self.subTest(repo=repo):
                area = peer.inspect(repo, DESTINATION, "create")
                admin = Path(os.fsdecode(git(repo, "rev-parse", "--absolute-git-dir").strip()))
                lock = admin / "index.lock"
                lock.touch()
                with self.assertRaisesRegex(control.Refused, "busy_index"):
                    with peer.receive(io.BytesIO(PAYLOAD), area, self.offer["content"]):
                        pass
                lock.unlink()
                with patch.object(workspace, "git", side_effect=stage), self.assertRaisesRegex(control.Refused, "changed_index"):
                    with peer.receive(io.BytesIO(PAYLOAD), area, self.offer["content"]):
                        pass
                self.assertEqual(git(repo, "show", ":" + DESTINATION), b"editor")
                self.assertFalse((repo / DESTINATION).exists())
                self.assertFalse(list((repo / "Inbox").glob(".whitewh-*")))

    def test_exclusive_publish_handles_a_last_moment_save_and_truncated_stream(self):
        for data in (PAYLOAD[:-1], PAYLOAD[:-1] + b"Z"):
            with self.assertRaises(control.Refused):
                with peer.receive(io.BytesIO(data), self.offer["area"], self.offer["content"]):
                    self.fail("unvalidated payload")
        link = os.link

        def race(*args, **kwargs):
            self.destination.write_bytes(b"new local save")
            link(*args, **kwargs)

        with patch.object(os, "link", side_effect=race), self.assertRaises(FileExistsError):
            with peer.receive(io.BytesIO(PAYLOAD), self.offer["area"], self.offer["content"]):
                pass
        self.assertEqual(self.destination.read_bytes(), b"new local save")
        self.assertFalse(list(self.destination.parent.glob(".whitewh-*")))

    def test_protocol_limits_and_remote_command_quoting(self):
        for raw in (b'{"op":1,"op":2}\n', b'{}', b' ' * peer.FRAME + b'{}\n'):
            with self.assertRaises(control.Refused):
                peer.frame(io.BytesIO(raw))
        route = sync._route("worker", "/a b/sync_peer.py", "/box/with'quote")
        cmd = self.argv(route)
        self.assertIn("-oBatchMode=yes", cmd)
        self.assertIn("-oStrictHostKeyChecking=yes", cmd)
        self.assertEqual(shlex.split(cmd[-1]), ["/usr/bin/python3", "-IB", route["script"], "serve",
                                                "--store", route["store"]])


# Keep the owner process alive only for this test. EOF, timeout or failure exits
# the TemporaryDirectory and cleans up the synthetic bundle, kit and both grants.
REMOTE_FIXTURE = """
import base64, json, os, signal, subprocess, sys, tempfile
from pathlib import Path
def expired(*_):
    raise TimeoutError
signal.signal(signal.SIGALRM, expired)
signal.alarm(180)
with tempfile.TemporaryDirectory(dir='/tmp', prefix='whitewh-test-') as name:
    root = Path(name).resolve()
    for path, data in json.loads(sys.stdin.buffer.readline()).items():
        target = root / path
        assert target.is_relative_to(root) and '..' not in target.parts
        target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        target.write_bytes(base64.b64decode(data))
    env = dict(PATH='/usr/bin:/bin', LC_ALL='C', GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1')
    subprocess.run(['/usr/bin/git', '-c', 'core.hooksPath=/dev/null', 'clone', '--quiet', '--template=',
                    'test.bundle', 'game'], cwd=root, env=env, check=True, timeout=20)
    print(root, flush=True)
    sys.stdin.buffer.read(1)
"""


@unittest.skipUnless(sys.platform == "linux" and os.getenv("WHITEWH_TEST_SSH_ALIAS"),
                     "Set WHITEWH_TEST_SSH_ALIAS for the disposable SSH test")
class Remote(unittest.TestCase):
    def test_operator_to_ssh_and_back(self):
        alias = os.environ["WHITEWH_TEST_SSH_ALIAS"]
        ssh = sync._argv(sync._route(alias, "/kit/sync_peer.py", "/grant"))[:-1]

        def remote(*cmd):
            reply = subprocess.check_output([*ssh, shlex.join(list(map(str, cmd)))], timeout=30)
            return json.loads(reply)

        def controller(action, args, *extra):
            cmd = [sys.executable, "-IB", sync.__file__, action, *args, *extra]
            return json.loads(subprocess.check_output(cmd, timeout=45))

        with tempfile.TemporaryDirectory(dir="/tmp") as name:
            root = Path(name).resolve()
            repo, head = project(root)
            payload = {"test.bundle": workspace.git(repo, "bundle", "create", "-", "HEAD", "refs/heads/base")}
            # Only the reviewed modules imported by sync_peer are needed on the other computer.
            for folder, files in (
                    ("examples/whitewh", "sync_peer workspace control source_archive configure import_fork "
                                         "continuity resume whitewh"),
                    ("examples/provider-build", "provider_build"),
                    ("examples/revision-desk", "review_git"),
                    ("scripts/extensions/provider_lab", "protocol channel checkpoint views desktop session_update "
                                                       "session_events session_host session_views")):
                for module in files.split():
                    path = f"{folder}/{module}.py"
                    payload[path] = (control.KIT / path).read_bytes()
            raw = control.encode({k: base64.b64encode(v).decode("ascii") for k, v in payload.items()})
            cmd = [*ssh, shlex.join(["/usr/bin/python3", "-IB", "-c", REMOTE_FIXTURE])]
            with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as fixture:
                try:
                    with peer.timeout(30):
                        fixture.stdin.write(raw + b"\n")
                        fixture.stdin.flush()
                        directory = fixture.stdout.readline(1024).decode().strip()
                    self.assertRegex(directory, r"^/(private/)?tmp/whitewh-test-[a-zA-Z0-9_-]+$")
                    other = Path(directory) / "game"
                    script = other.parent / "examples/whitewh/sync_peer.py"
                    inspect = ["/usr/bin/python3", "-IB", script, "inspect", "--repo", other]
                    area = remote(*inspect)
                    self.assertEqual(area["head"], head)
                    operator, identity = install(root, repo, area, alias)
                    for upload in (True, False):
                        request = secrets.token_hex(16)
                        store = other.parent / request
                        offer = remote(*prepare(script, other, store, identity, head, request, upload))
                        args = inputs(script, store, operator, head, request, upload)
                        proposal = controller("plan", args)
                        self.assertEqual(proposal["scope"]["offer"], offer)
                        result = controller("send", args, "--scope", proposal["scopeSha256"])
                        self.assertEqual(result["status"], "created")
                        self.assertEqual(result["receipt"]["sha256"], control.digest(PAYLOAD))
                        self.assertEqual(controller("status", args[:4]), result)
                        if upload:
                            actual = remote(*inspect, "--read", DESTINATION)
                            self.assertEqual(actual["sha256"], control.digest(PAYLOAD))
                    self.assertEqual((repo / "Inbox/back").read_bytes(), PAYLOAD)
                    self.assertEqual((repo / SOURCE).read_bytes(), PAYLOAD)
                finally:
                    fixture.stdin.close()
                    self.assertEqual(fixture.wait(timeout=15), 0)


if __name__ == "__main__":
    unittest.main()
