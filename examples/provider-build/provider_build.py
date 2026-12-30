"""Trusted, one-build provider example. Never run a caller-supplied project."""
from contextlib import contextmanager, ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import threading
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "revision-desk"))
try:
    from review_git import ReviewError, git, packet, run_bounded
finally:
    sys.path.pop(0)


SOURCE = b"""#include <stdio.h>
int main(void) {
    int total = 0;
    for (int i = 1; i <= 30; ++i) total += i * i;
    printf("%d\\n", total);
    return 0;
}
"""
BASE = "refs/heads/base"


def _sha(data):
    return hashlib.sha256(data).hexdigest()


def _require(condition, code):
    if not condition:
        raise ReviewError(code)


def _request(value):
    _require(isinstance(value, str) and re.fullmatch(r"[a-zA-Z0-9._:-]{1,128}", value),
             "invalid_request")
    return _sha(value.encode())


def _pin(stack, path, *, directory=False):
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    fd = os.open(path, flags | (os.O_DIRECTORY if directory else 0))
    stack.callback(os.close, fd)
    return os.fstat(fd)


def _read(path, limit, pinned=None):
    with open(path, "rb", opener=lambda name, flags: os.open(name, flags | os.O_NOFOLLOW | os.O_NONBLOCK)) as f:
        info = os.fstat(f.fileno())
        _require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= limit
                 and (pinned is None or (os.path.samestat(info, pinned)
                                         and info.st_mode == pinned.st_mode)), "changed_file")
        raw = f.read(limit + 1)
        end = path.lstat()
        _require(len(raw) == info.st_size and os.path.samestat(info, end)
                 and info.st_ctime_ns == end.st_ctime_ns, "changed_file")
        return raw


def _compile(folder, source, stack):
    """Only these fixed, independently checked bytes may reach the compiler."""
    _require(source == SOURCE, "unexpected_source")
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C", "TMPDIR": str(folder)}
    run_bounded(folder, ["/usr/bin/cc", "-std=c99", "-O2", "-x", "c", "-", "-o", "sum"],
                env, source, 4096, 20)
    binary = folder / "sum"
    pin = _pin(stack, binary)
    digest = _sha(_read(binary, 1 << 20, pin))
    output = run_bounded(folder, ["./sum"], env, b"", 32, 5)
    _require(output == b"9455\n", "unexpected_output")
    _require(_sha(_read(binary, 1 << 20, pin)) == digest, "changed_artifact")
    return int(output), pin, digest


class _Build:
    def __init__(self, root, stack):
        self.checkout = root / "checkout"
        self.artifact = root / "sum"
        self._stack = stack
        self._closed = False
        self._lock = threading.Lock()
        self._attempted = False
        self._receipt = None
        self._lease = uuid.uuid4().hex

        repo = root / "project"
        repo.mkdir()
        git(repo, "init", "--template=", "-b", "base")
        git(repo, "config", "user.name", "Fixture")
        git(repo, "config", "user.email", "fixture@example.invalid")
        (repo / "sum.c").write_bytes(b"int main(void) { return 0; }\n")
        git(repo, "add", "sum.c")
        git(repo, "commit", "-m", "Create a build fixture")
        git(repo, "switch", "-c", "candidate")
        (repo / "sum.c").write_bytes(SOURCE)
        git(repo, "commit", "-am", "Report the sum of squares")
        self._head = git(repo, "rev-parse", "HEAD").decode().strip()
        git(repo, "worktree", "add", "--detach", str(self.checkout), self._head)
        self._directory = _pin(stack, self.checkout, directory=True)
        self._marker = _pin(stack, self.checkout / ".git")
        self._admin = repo / ".git" / "worktrees" / self.checkout.name
        self._admin_id = _pin(stack, self._admin, directory=True)
        self._packet = packet(self.checkout, BASE, self._head, reference=True, preparing=True)

    def _check(self):
        _require(not self._closed, "lease_closed")
        repo = self.checkout
        marker = repo / ".git"
        _require(os.path.samestat(repo.lstat(), self._directory)
                 and os.path.samestat(self._admin.lstat(), self._admin_id)
                 and _read(marker, 8192, self._marker) == b"gitdir: " + os.fsencode(self._admin) + b"\n"
                 and _read(self._admin / "gitdir", 8192) == os.fsencode(marker) + b"\n",
                 "changed_checkout")
        _require(not git(repo, "branch", "--show-current")
                 and git(repo, "rev-parse", "HEAD", "refs/heads/candidate").splitlines()
                 == [self._head.encode()] * 2, "changed_head")
        _require(packet(repo, BASE, self._head, reference=True, preparing=True) == self._packet,
                 "changed_review")
        source = git(repo, "cat-file", "blob", self._head + ":sum.c", limit=4096)
        _require(source == SOURCE and _read(repo / "sum.c", 4096) == source
                 and not git(repo, "status", "--porcelain", "--untracked-files=all", "--ignored"),
                 "dirty_checkout")
        return source

    def build(self, request_id):
        """One attempt. An identical completed request reads its original receipt."""
        with self._lock:
            request = _request(request_id)
            if self._attempted:
                _require(self._receipt is not None, "unconfirmed_build")
                self._verify(request, self._receipt)
                return self._receipt.copy()
            source = self._check()
            self._attempted = True
            with tempfile.TemporaryDirectory(dir=self.artifact.parent) as temp:
                folder = Path(temp)
                value, self._file, digest = _compile(folder, source, self._stack)
                output = folder / "sum"
                self._check()
                # A pre-existing path must survive, even on an interrupted build.
                os.link(output, self.artifact, follow_symlinks=False)
            self._check()
            _require(_sha(_read(self.artifact, 1 << 20, self._file)) == digest, "changed_artifact")
            self._receipt = dict(lease=self._lease, requestSha256=request, head=self._head,
                                 tree=json.loads(self._packet)["tree"], reviewSha256=_sha(self._packet),
                                 artifactSha256=digest, value=value)
            return self._receipt.copy()

    def _verify(self, request, receipt):
        self._check()
        _require(self._receipt is not None and request == self._receipt["requestSha256"]
                 and isinstance(receipt, dict) and receipt == self._receipt
                 and type(receipt["value"]) is int, "stale_result")
        _require(_sha(_read(self.artifact, 1 << 20, self._file)) == self._receipt["artifactSha256"],
                 "changed_artifact")
        return self._receipt["value"]

    def verify(self, request_id, receipt):
        """Recheck the original lease, heads, checkout and file. Never rerun it."""
        with self._lock:
            return self._verify(_request(request_id), receipt)


@contextmanager
def fixture():
    """Own a newly generated Git project, linked checkout and single build result."""
    with tempfile.TemporaryDirectory(prefix="provider-build-") as root, ExitStack() as stack:
        job = _Build(Path(root).resolve(), stack)
        try:
            yield job
        finally:
            with job._lock:
                job._closed = True


if __name__ == "__main__":
    with fixture() as job:
        request = str(uuid.uuid4())
        receipt = job.build(request)
        job.verify(request, receipt)
        print(json.dumps(receipt, sort_keys=True))
