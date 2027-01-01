"""One trusted stdio exchange with a configured WhiteWh Linux or macOS worker."""

from contextlib import contextmanager, suppress
import hashlib
import json
import os
from pathlib import Path
import signal
import sys
import tarfile
import tempfile
import time
from types import SimpleNamespace


HERE = Path(__file__).resolve().parent
CONFIG = HERE / "worker-link.json"
ERROR = b'{"error":"worker_link_unavailable"}\n'


def _refuse():
    with suppress(OSError):
        os.write(2, ERROR)
    return 2


sys.path.insert(0, str(HERE))
try:
    import worker
    from worker import _require, canonical, runner, source, workspace
except Exception:
    if __name__ == "__main__":
        raise SystemExit(_refuse()) from None
    raise
finally:
    sys.path.pop(0)


def _path(text):
    _require(type(text) is str and text.isprintable() and len(os.fsencode(text)) <= 4096,
             "invalid_path")
    path = Path(text)
    _require(path.is_absolute() and str(path) == text and path.resolve(strict=True) == path, "invalid_path")
    return path


def _policy():
    """Keep local paths, file identities and recipe data on the worker."""
    directory = HERE.stat()
    _require(directory.st_uid in (0, os.geteuid()) and not directory.st_mode & 0o022, "unsafe_installation")
    before = worker._file(CONFIG, 16384)
    raw = worker._read(CONFIG, 16384, before)
    config = json.loads(raw.decode("utf-8"), object_pairs_hook=runner._unique)
    fields = {"version", "root", "recipe", "recipeSha256", "slots", "wait"}
    _require(type(config) is dict and set(config) == fields and type(config["version"]) is int
             and config["version"] == 1 and runner._hex(config["recipeSha256"]), "invalid_policy")
    root, recipe = _path(config["root"]), _path(config["recipe"])
    identity = worker.identity(root)
    pool = runner.pool_info(root / "pool", count=config["slots"], wait=config["wait"])
    folder = worker._folder(recipe.parent)
    recipe_stamp = workspace._stamp(worker._file(recipe, 32768))
    spec, sha, _ = runner._recipe(SimpleNamespace(recipe=recipe), root)
    _require(sha == config["recipeSha256"] and worker._supports_recipe(spec)
             and workspace._stamp(worker._file(recipe, 32768)) == recipe_stamp
             and workspace._stamp(CONFIG.lstat()) == workspace._stamp(before), "changed_policy")
    platform = worker.backend().toolchain([spec["build"], *spec["suites"]])
    _require(not platform["missing"], "missing_worker_tools")
    hello = dict(version=2, workerSha256=identity, recipeSha256=sha, slots=pool["count"], wait=pool["wait"],
                 capacity=pool["capacity"], platform=worker.platform_name(), runtimeSha256=worker._runtime(),
                 platformSha256=worker._digest(platform))
    return SimpleNamespace(hello=hello, root=root, recipe=recipe, suites=[s["name"] for s in spec["suites"]],
                           pool=pool, pins=(workspace._stamp(before), worker._sha(raw), folder, recipe_stamp))


@contextmanager
def _deadline(seconds):
    """A slow sender cannot restart the timer with another byte."""
    def expired(*_):
        raise TimeoutError

    _require(seconds > 0, "expired")
    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.setitimer(signal.ITIMER_REAL, seconds)
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


def _line(reader, seconds):
    with _deadline(seconds):
        raw = reader.readline(4097)
    if not raw:
        return None
    _require(len(raw) <= 4096 and raw.endswith(b"\n"), "invalid_frame")
    item = json.loads(raw.decode("ascii"), object_pairs_hook=runner._unique)
    _require(type(item) is dict and canonical(item) + b"\n" == raw, "invalid_frame")
    return item


def _emit(value):
    # Unbuffered writes also avoid an interpreter flush after a broken pipe.
    raw = memoryview(canonical(value) + b"\n")
    _require(len(raw) <= 32769, "oversize_response")
    with _deadline(60):
        while raw:
            written = os.write(1, raw)
            _require(written, "disconnected")
            raw = raw[written:]


def _create(path):
    return os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o600), "wb")


def _receive(reader, job, request, size):
    with _create(job.request) as out:
        out.write(canonical(request))
    sha = hashlib.sha256()
    with _create(job.snapshot) as out, _deadline(min(600, request["expires"] - time.time())):
        while size:
            block = reader.read(min(size, 1 << 20))
            _require(block and out.write(block) == len(block), "short_transfer")
            sha.update(block)
            size -= len(block)
    _require(sha.hexdigest() == request["snapshotSha256"], "changed_transfer")


def _exchange(reader):
    policy = _policy()
    _emit(dict(policy.hello, available=runner.available_slots(policy.root / "pool", policy.pool)))
    frame = _line(reader, 60)
    if frame is None:
        return
    _require(_policy() == policy, "changed_policy")
    if frame.get("op") == "status":
        _require(set(frame) == {"op", "request"}, "invalid_frame")
        _emit(worker.status(policy.root, worker._id(frame["request"])))
        return

    _require(set(frame) == {"op", "request", "bytes"} and frame["op"] == "plan", "invalid_frame")
    req = worker._request(frame["request"])
    size, now = frame["bytes"], time.time()
    _require(type(size) is int and 0 < size <= source.MAX_ARCHIVE and size % tarfile.RECORDSIZE == 0
             and now < req["expires"] <= now + 86400 and req["suites"] == policy.suites
             and req.get("platform", "linux") == policy.hello["platform"]
             and all(req[k] == policy.hello[k] for k in ("workerSha256", "recipeSha256")), "invalid_transfer")
    with tempfile.TemporaryDirectory(prefix="whitewh-link-", dir="/tmp") as inbox:
        incoming = Path(inbox).resolve(strict=True)
        job = worker.Job(policy.root, incoming / "request.json", incoming / "source.tar",
                         policy.recipe, policy.hello["slots"], policy.hello["wait"])
        _receive(reader, job, req, size)
        # The worker checks the canonical tar, member and unpacked limits,
        # local runtime, command budgets and single-use admission records.
        review = worker.plan(job)
        _require(_policy() == policy and review["scope"]["request"] == req
                 and review["scope"]["platformSha256"] == policy.hello["platformSha256"]
                 and time.time() < req["expires"], "changed_policy")
        _emit(review)
        approval = _line(reader, min(300, req["expires"] - time.time()))
        if approval is None:
            return
        _require(approval == {"op": "run", "scopeSha256": review["scopeSha256"]}
                 and _policy() == policy, "changed_proposal")

        def before_admit():
            # The operator may have withdrawn approval while the job queued.
            _require(_policy() == policy, "changed_policy")

        _emit(worker.run(job, review["scopeSha256"], before_admit=before_admit))


def main():
    try:
        _require(sys.platform in ("linux", "darwin") and len(sys.argv) == 1
                 and not sys.stdin.isatty() and not sys.stdout.isatty(), "invalid_endpoint")
        _exchange(sys.stdin.buffer)
        return 0
    except (Exception, KeyboardInterrupt):
        # Refusal provides no execution evidence. Query the original request.
        return _refuse()


if __name__ == "__main__":
    raise SystemExit(main())
