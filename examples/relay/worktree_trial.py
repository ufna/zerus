"""Trusted external module running with the user's OS rights, without isolation.

Only for qualify.py's private TemporaryDirectory. Call worktree_trial.build(root,
rid, build) with its fixed sample builder. The provider supplies only rid. The
repository and the single-use reservation last exactly as long as that fixture.
No live checkout, production merge, or agent authority is involved.
"""

from hashlib import sha256
import json
import os
from pathlib import Path
import re
import secrets
import subprocess


BASE = "refs/heads/base"


def _encode(record):
    return json.dumps(record, sort_keys=True, separators=(",", ":")).encode("ascii")


def _digest(data):
    return sha256(data).hexdigest()


class Trial:
    def __init__(self, root, request_id, build_sample):
        if not re.fullmatch(r"[a-z0-9.-]{1,64}", request_id):
            raise ValueError("invalid request")
        root = Path(root).resolve(strict=True)
        root.relative_to(Path(os.environ.get("TMPDIR") or "/tmp").resolve())
        key = _digest(request_id.encode("ascii"))
        self.directory = root / ("relay-" + key)
        # A second invocation cannot silently create another attempt.
        self.directory.mkdir(mode=0o700)
        self.repo = self.directory / "fixture"
        self.checkout = self.directory / "worker"
        self.repo.mkdir()
        self.git("init", "--template=", "--initial-branch=base")
        (self.repo / "sample.py").write_bytes(b"# Pending build\n")
        self.git("add", "--", "sample.py")
        self.git("commit", "-m", "Synthetic base")
        self.base = self.git("rev-parse", BASE).strip().decode("ascii")
        self.git("worktree", "add", "--detach", str(self.checkout), self.base)
        if self.git("rev-parse", "HEAD", worker=True).strip().decode() != self.base:
            raise RuntimeError("wrong starting commit")

        # qualify.build writes the fixed program and checks the compiled
        # artifact's output and hash. Commit only the exact bytes it verified.
        checked = build_sample(self.checkout, request_id)
        result = {"request": request_id, "input": self.digest("sample.py"),
                  "artifact": self.digest("sample.pyc"), "verified": True}
        if _encode(checked) != _encode(result):
            raise ValueError("wrong build receipt")
        self.ref = "refs/relay/results/" + key
        result.update(base=self.base, resultRef=self.ref, check="stdout=465",
                      trial=secrets.token_hex(16))
        self.git("add", "--", "sample.py", "sample.pyc", worker=True)
        self.git("commit", "-m", _encode(result).decode("ascii"), worker=True)
        self.head = self.git("rev-parse", "HEAD", worker=True).strip().decode("ascii")
        result["head"] = self.head
        self._expected = _encode(result)

    def git(self, *args, worker=False, data=b""):
        env = {"HOME": str(self.directory), "PATH": os.defpath, "LC_ALL": "C",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
               "GIT_CEILING_DIRECTORIES": str(self.directory),
               "GIT_NO_REPLACE_OBJECTS": "1", "GIT_NO_LAZY_FETCH": "1",
               "GIT_ALLOW_PROTOCOL": "", "GIT_TERMINAL_PROMPT": "0"}
        cmd = ["git", "-c", "core.hooksPath=" + os.devnull, "-c", "protocol.allow=never",
               "-c", "user.name=Relay", "-c", "user.email=fixture.invalid", *args]
        return subprocess.run(cmd, input=data, capture_output=True, check=True, env=env,
                              cwd=self.checkout if worker else self.repo, timeout=5).stdout

    def digest(self, name):
        path = self.checkout / name
        if path.is_symlink() or not path.is_file():
            raise ValueError("invalid build file")
        return _digest(path.read_bytes())

    def result(self):
        return json.loads(self._expected)

    def observed_head(self):
        """Read-only reconciliation. Absence never authorizes another write."""
        fields = self.git("for-each-ref", "--format=%(refname) %(objectname) %(symref)", self.ref).split()
        if len(fields) == 2 and fields[0] == self.ref.encode("ascii"):
            return fields[1].decode("ascii")

    def publish(self, result):
        if _encode(result) != self._expected:
            raise ValueError("foreign result")
        if (self.git("rev-parse", "HEAD", worker=True).strip().decode() != self.head or
                self.git("rev-list", "--parents", "-1", self.head).split() !=
                [self.head.encode(), self.base.encode()]):
            raise ValueError("candidate changed")
        for name, field in (("sample.py", "input"), ("sample.pyc", "artifact")):
            if self.digest(name) != result[field] or _digest(self.git("show", self.head + ":" + name)) != result[field]:
                raise ValueError("build bytes changed")
        transaction = (f"start\nverify {BASE} {self.base}\ncreate {self.ref} {self.head}\n"
                       "prepare\ncommit\n").encode("ascii")
        # No retry, even after an uncertain Git response. The caller may
        # inspect the dedicated ref or stop the experiment.
        with (self.directory / "attempt").open("xb") as file:
            file.write(self._expected)
            file.flush()
            os.fsync(file.fileno())
        try:
            self.git("update-ref", "--no-deref", "--stdin", data=transaction)
            if self.observed_head() != self.head:
                raise RuntimeError("unknown publication outcome")
        except (OSError, subprocess.SubprocessError) as error:
            raise RuntimeError("unconfirmed publication, do not retry") from error
        return dict(self.result(), status="confirmed")


def build(root, request_id, build_sample):
    trial = Trial(root, request_id, build_sample)
    return trial.publish(trial.result())
