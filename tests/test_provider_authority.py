"""Black-box session.owner/1 checks against an explicit build and disposable profiles.

Run from a non-agent test runner with HGS_TEST_BIN pointing at the CLI.
No installed account, session, network or real agent is part of this fixture.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
import uuid


def uid():
    return str(uuid.uuid4())


class Owner:
    def __init__(self, base):
        base.mkdir(mode=0o700)
        self.directory = base / "empty project"
        self.env = dict(PATH="/usr/bin:/bin", HOME=str(base), LANG="en_US.UTF-8")
        for key in ("HGS_STATE_DIR", "HGS_CONFIG_DIR", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"):
            path = base / key
            path.mkdir(mode=0o700)
            self.env[key] = str(path)
        self.directory.mkdir(mode=0o700)
        self.id = self.run(["graph", "snapshot", "--json"])["machine_id"]

    def run(self, args, data=None, error=None, **extra):
        result = subprocess.run(
            [str(Path(os.environ["HGS_TEST_BIN"]).resolve()), *args],
            cwd=self.directory, env=dict(self.env, **extra),
            input=json.dumps(data) if data is not None else "",
            text=True, capture_output=True, timeout=15)
        if result.returncode != (1 if error else 0):
            raise AssertionError(f"{args} returned {result.returncode} {result.stderr[:160]}")
        if error is not None:
            code = json.loads(result.stderr)["error"]
            if code != error:
                raise AssertionError(f"{args} returned {code} instead of {error}")
            return
        return json.loads(result.stdout)

    def cli(self, op, data, **kw):
        return self.run(["extension", "provider", op, "--json"], data, **kw)


@unittest.skipUnless(os.environ.get("HGS_TEST_BIN") and sys.platform in ("linux", "darwin"),
                     "requires HGS_TEST_BIN on Linux or macOS")
class OwnerAccess(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.a = Owner(self.root / "one")
        self.scope = dict(package="example.runner", project=uid(), generation=uid(),
                          sha256="d" * 64, limit=3, per_hour=2, expires=int(time.time()) + 600)

    def approval(self, owner):
        slot = dict(target=uuid.uuid4().hex, slot=0, agent="codex", folder=str(owner.directory))
        return dict(self.scope, owner=owner.id, slots=[slot], key=uid())

    def test_local_veto_survives_disconnect_and_never_resumes_old_access(self):
        a, b = self.a, Owner(self.root / "two")
        self.assertNotEqual(a.id, b.id)
        spec = self.approval(a)
        b.cli("authorize", spec, error="scope")
        b.cli("authorize", self.approval(b))
        grant = a.cli("authorize", spec)["grant"]
        self.assertEqual(grant, a.cli("authorize", spec)["grant"])
        choice = dict(grant=grant, owner=a.id)
        a.cli("suspend", choice, error="local_terminal", HGS_SESSION="test")
        self.assertTrue(a.cli("access", {})["entries"][0]["active"])
        self.assertEqual(a.cli("suspend", choice)["status"], "suspended")
        page = a.cli("access", {})
        self.assertNotIn(spec["key"], json.dumps(page))
        self.assertNotIn(str(a.directory), json.dumps(page))
        entry, = page["entries"]
        self.assertTrue(entry["blocked"])
        self.assertFalse(entry["active"])
        self.assertTrue(b.cli("access", {})["entries"][0]["active"])
        delayed = dict(grant=grant, key=spec["key"], request=uid(), input_sha256="b" * 64,
                       target=spec["slots"][0]["target"], slot=0)
        self.assertEqual(a.cli("start", delayed), {"status": "refused"})
        fresh = dict(spec, generation=uid(), key=uid())
        a.cli("authorize", fresh, error="closed")
        self.assertEqual(a.cli("unblock", choice)["status"], "unblocked")
        self.assertEqual(a.cli("start", dict(delayed, request=uid())), {"status": "refused"})
        self.assertFalse(a.cli("access", {})["entries"][0]["active"])
        later = a.cli("authorize", fresh)["grant"]
        a.cli("suspend", choice, error="stale")
        first = a.cli("access", {"limit": 1})
        self.assertEqual(first["entries"][0]["grant"], grant)
        second = a.cli("access", {"after": first["next"], "limit": 1})
        self.assertEqual(second["entries"][0]["grant"], later)
        self.assertIsNone(second["next"])

    def test_approval_is_conditional_on_the_original_selected_directory(self):
        approval = self.approval(self.a)
        path = self.a.directory
        meta = path.stat()
        approval["slots"][0]["expected_directory"] = [meta.st_dev, meta.st_ino]
        saved = path.rename(path.with_name("original"))
        path.mkdir()
        self.a.cli("authorize", approval, error="folder")
        self.assertEqual(self.a.cli("access", {})["entries"], [])
        path.rmdir()
        saved.rename(path)
        first = self.a.cli("authorize", approval)
        self.assertEqual(first["grant"], self.a.cli("authorize", approval)["grant"])

    def test_cancel_before_registration_response(self):
        spec = self.approval(self.a)
        cancel = {k: spec[k] for k in ("owner", "package", "project", "generation", "key")}
        self.a.cli("close", cancel)
        self.a.cli("close", cancel)
        self.a.cli("authorize", spec, error="closed")
        self.assertEqual(self.a.cli("access", {})["entries"], [])

    def test_refuse_noncanonical_spelling_before_grant_or_launch(self):
        approval = self.approval(self.a)
        path = self.a.directory
        for folder in (f"{path}/", f"{path.parent}//{path.name}", f"{path.parent}/./{path.name}"):
            with self.subTest(folder=folder):
                approval["slots"][0]["folder"] = folder
                self.a.cli("authorize", approval, error="slot")
                self.assertEqual(self.a.cli("access", {})["entries"], [])


if __name__ == "__main__":
    unittest.main()
