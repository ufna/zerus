"""Measure one pinned WhiteWh snapshot on an independent, offline Linux or macOS worker."""

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys
import tarfile
import tempfile
import time

if __name__ == "__main__" and sys.platform not in ("linux", "darwin"):
    print('{"error":"unsupported_host"}', file=sys.stderr)
    raise SystemExit(2)

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import runner
    from runner import ReviewError, _read, _require, _sha, canonical, sandbox, source, workspace
    import provider_build
    import review_git
    import runner_macos
finally:
    sys.path.pop(0)


@dataclass(frozen=True)
class Job:
    root: Path
    request: Path
    snapshot: Path
    recipe: Path
    slots: int = 1
    wait: int = 0


def _digest(value):
    return _sha(canonical(value))


def _id(value):
    _require(isinstance(value, str) and re.fullmatch("[0-9a-f]{32}", value), "invalid_request_id")
    return value


def _request(value):
    fields = {"version", "request", "workerSha256", "scopeSha256", "snapshotSha256",
              "recipeSha256", "suites", "expires"}
    _require(type(value) is dict and type(value.get("version")) is int and value["version"] in (1, 2),
             "invalid_request")
    if value["version"] == 2:
        fields.add("platform")
        _require(value.get("platform") in ("linux", "macos"), "invalid_worker_platform")
    _require(set(value) == fields and type(value["expires"]) is int and 0 < value["expires"] < 2**40
             and all(runner._hex(value[k]) for k in
                     ("workerSha256", "scopeSha256", "snapshotSha256", "recipeSha256")),
             "invalid_request")
    _id(value["request"])
    names = value["suites"]
    _require(type(names) is list and 1 <= len(names) <= 8 and all(runner._id(s) and s != "build" for s in names)
             and len(set(names)) == len(names), "invalid_suites")
    return value


def platform_name():
    _require(sys.platform in ("linux", "darwin"), "unsupported_host")
    return "macos" if sys.platform == "darwin" else "linux"


def backend():
    return runner_macos if platform_name() == "macos" else sandbox


def _folder(path):
    _require(path.is_absolute() and path.resolve(strict=True) == path
             and not any(workspace._exists(p / ".git") for p in (path, *path.parents)), "private_directory")
    info = path.lstat()
    _require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid() and not info.st_mode & 0o077,
             "private_directory")
    return workspace.identity_of(path, info)


def identity(root):
    """Local identity to pin through a trusted channel before sending any project bytes."""
    worker = _folder(root)
    runner.pool_info(root / "pool")
    return worker


def _file(path, limit):
    info = path.lstat()
    _require(info.st_uid == os.geteuid() and not info.st_mode & 0o7177 and 0 < info.st_size <= limit,
             "private_file")
    workspace._stamp(info)
    return info


def _document(path, limit):
    return json.loads(_read(path, limit, _file(path, limit)), object_pairs_hook=runner._unique)


def _member(header, read):
    """Accept only the exact headers workspace._archive emits, including one bounded PAX path."""
    prefix = b""
    if header[156:157] == tarfile.XHDTYPE:
        size = int(header[124:135], 8)
        _require(0 < size <= 1100, "invalid_archive")
        payload = read((size + 511) // 512 * 512)
        prefix = header + payload
        record = re.fullmatch(rb"[0-9]{1,4} path=(.+)\n", payload[:size])
        _require(record, "invalid_archive")
        name = record[1].decode("utf-8")
        header = read(512)
    else:
        name = header[:100].partition(b"\0")[0].decode("ascii")
    parts = name.split("/")
    _require(name.isprintable() and len(name.encode()) <= 1024 and len(parts) <= 32 and "\\" not in name
             and all(p.lower() not in ("", ".", "..", ".git") for p in parts), "unsafe_path")
    member = tarfile.TarInfo(name)
    member.mode, member.size = int(header[100:107], 8), int(header[124:135], 8)
    _require(member.mode in (0o644, 0o755) and 0 <= member.size <= source.MAX_BLOB
             and member.tobuf(tarfile.PAX_FORMAT) == prefix + header, "invalid_archive")
    return member


def _snapshot(path, digest, tree):
    """Stream a bounded canonical archive, never delegate paths or link creation to an extractor."""
    original = _file(path, source.MAX_ARCHIVE)
    sha, names, folders, pins = hashlib.sha256(), [], set(), {}
    total = 0
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as stream:
        _require(workspace._stamp(os.fstat(fd)) == workspace._stamp(original), "changed_snapshot")

        def read(count):
            data = stream.read(count)
            _require(len(data) == count and stream.tell() <= original.st_size, "invalid_archive")
            sha.update(data)
            return data

        while (header := read(512)) != bytes(512):
            member = _member(header, read)
            name, size = member.name, member.size
            _require(not names or names[-1][0] < name, "invalid_order")
            names.append((name,))
            folders.update(Path(name).parents)
            total += size
            _require(len(names) <= source.MAX_FILES and total <= source.MAX_TOTAL and len(folders) <= 4096,
                     "source_limit")
            data = read(size)
            pad = -size % 512
            _require(read(pad) == bytes(pad), "invalid_archive")
            if tree:
                target = tree / name
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as out:
                    out.write(data)
                target.chmod(member.mode)
                os.utime(target, (1, 1))
                _require(_read(target, source.MAX_BLOB) == data, "changed_snapshot")
                pins[target] = runner._pin(target)
        end = 512 + (-(stream.tell() + 512) % tarfile.RECORDSIZE)
        _require(names and read(end) == bytes(end) and stream.tell() == original.st_size, "invalid_archive")
        _require(workspace._stamp(os.fstat(fd)) == workspace._stamp(original)
                 and sha.hexdigest() == digest, "changed_snapshot")
    workspace._paths(names)
    if tree:
        for folder in folders:
            target = tree / folder
            target.chmod(0o755)
            os.utime(target, (1, 1))
            pins[target] = runner._pin(target)
    return dict(files=len(names), sourceBytes=total, archiveBytes=original.st_size), pins


def _identity(job):
    _require(job.request.parent == job.snapshot.parent and job.request != job.snapshot
             and not job.recipe.is_relative_to(job.request.parent)
             and not job.root.is_relative_to(job.request.parent)
             and not job.request.is_relative_to(job.root), "separate_inputs_required")
    return _digest([_folder(job.request.parent), _folder(job.recipe.parent),
                    *[[str(path), workspace._stamp(_file(path, limit))] for path, limit in
                      ((job.request, 4096), (job.snapshot, source.MAX_ARCHIVE), (job.recipe, 32768))]])


def _runtime():
    return _digest([_sha(Path(m).read_bytes()) for m in
                    (__file__, Path(__file__).with_name("worker_link.py"), runner.__file__,
                     sandbox.__file__, runner_macos.__file__, source.__file__, workspace.__file__,
                     provider_build.__file__, review_git.__file__)])


def _check(job, scope, steps):
    _require(_folder(job.root) == scope["workerSha256"] and _identity(job) == scope["inputsSha256"]
             and platform_name() == scope["platform"] and _runtime() == scope["runtimeSha256"]
             and _digest(backend().toolchain(steps)) == scope["platformSha256"]
             and runner.pool_info(job.root / "pool", count=job.slots, wait=job.wait) == scope["resource"],
             "changed_inputs")


def _supports_recipe(spec):
    return not spec["cacheSeconds"] and not spec.get("buildCacheSeconds") and "units" not in spec["build"]


def _prepare(job, tree=None):
    worker = identity(job.root)
    resource = runner.pool_info(job.root / "pool", count=job.slots, wait=job.wait)
    inputs = _identity(job)
    request = _request(_document(job.request, 4096))
    _require(request["workerSha256"] == worker, "wrong_worker")
    _require(request.get("platform", "linux") == platform_name(), "wrong_worker_platform")
    now = time.time()
    _require(now < request["expires"] <= now + 86400, "invalid_expiry")
    key = request["request"]
    _require(not any(workspace._exists(job.root / (key + suffix)) for suffix in (".admitted", ".result")),
             "already_reserved")
    spec, recipe, _ = runner._recipe(job, job.root)
    _require(recipe == request["recipeSha256"], "changed_recipe")
    _require(_supports_recipe(spec), "worker_cache_disabled")
    suites = [step for step in spec["suites"] if step["name"] in request["suites"]]
    _require([s["name"] for s in suites] == request["suites"], "invalid_suites")
    steps = [spec["build"], *suites]
    platform = backend().toolchain(steps)
    _require(not platform["missing"], "missing_tools_" + "_".join(platform["missing"]))
    data, pins = _snapshot(job.snapshot, request["snapshotSha256"], tree)
    commands = [dict(name=s.get("name", "build"), tool=Path(s["argv"][0]).name, argvSha256=_digest(s["argv"]),
                     seconds=s["seconds"], memoryMiB=s["memoryMiB"], retries=s.get("retries", 0),
                     expected=s.get("sha256", s.get("stdoutSha256"))) for s in steps]
    scope = dict(request=request, workerSha256=worker, inputsSha256=inputs, runtimeSha256=_runtime(),
                 platform=platform_name(), platformSha256=_digest(platform), resource=resource, steps=commands,
                 source=data)
    _check(job, scope, steps)
    return dict(scope=scope, scopeSha256=_digest(scope)), steps, platform, pins


def plan(job):
    """Validate the transfer and local policy without queuing, writing a receipt or executing code."""
    return _prepare(job)[0]


def _write(root, identity, name, value):
    directory = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        _require(workspace.identity_of(root, os.fstat(directory)) == identity, "changed_worker")
        try:
            fd = os.open(name, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o400, dir_fd=directory)
        except FileExistsError:
            raise ReviewError("already_reserved") from None
        with os.fdopen(fd, "wb") as file:
            file.write(canonical(value))
            file.flush()
            os.fsync(fd)
        os.fsync(directory)
    finally:
        os.close(directory)


def _measure(job, scope, steps, platform, tree, pins):
    artifact = tree.parent / "artifact"
    measured = dict(measuredAt=int(time.time()), verdict="fail", steps=[], artifactBytes=0, artifactSha256=None)

    def unchanged():
        _require(all(runner._pin(path) == pin for path, pin in pins.items()), "changed_snapshot")

    def execute(**options):
        _check(job, scope, steps)
        unchanged()
        if index:
            _require(_sha(_read(artifact, sandbox.MAX_ARTIFACT)) == measured["artifactSha256"], "changed_artifact")
        options["deadline"] = min(deadline, options.get("deadline", deadline))
        value = backend().execute(platform, tree, step, artifact if index else None, **options)
        unchanged()
        return value

    deadline = time.monotonic() + (scope["request"]["expires"] - time.time())
    for index, step in enumerate(steps):
        outcome, data = runner._attempts(step, execute)
        outcome["name"] = step.get("name", "build")
        measured["steps"].append(outcome)
        if outcome["state"] != "passed":
            return measured
        if not index:
            _require(0 < len(data) <= sandbox.MAX_ARTIFACT, "missing_artifact")
            digest = _sha(data)
            measured.update(artifactSha256=digest, artifactBytes=len(data))
            if step.get("sha256", digest) != digest:
                outcome["state"] = "wrong_artifact"
                return measured
            with artifact.open("xb") as file:
                file.write(data)
            artifact.chmod(0o500)
            os.utime(artifact, (1, 1))
            pins[artifact] = runner._pin(artifact)
    measured["verdict"] = "pass"
    return measured


def run(job, expected, *, before_admit=None):
    """Reserve one use only after a bounded wait, a fresh review and a successful sandbox probe."""
    review = plan(job)
    _require(review["scopeSha256"] == expected, "different_proposal")
    with runner.slots(job.root / "pool", count=job.slots, wait=job.wait) as lease, \
            tempfile.TemporaryDirectory(prefix="whitewh-worker-", dir="/tmp") as scratch:
        tree = Path(scratch).resolve(strict=True) / "src"
        tree.mkdir(mode=0o700)
        current, steps, platform, pins = _prepare(job, tree)
        waited = lease.pop("waitedMs")
        scope = review["scope"]
        _require(review == current and scope["resource"] == lease, "changed_proposal")
        backend().execute(platform)
        _check(job, scope, steps)
        if before_admit is not None:
            before_admit()
        req, worker = scope["request"], scope["workerSha256"]
        _require(time.time() < req["expires"], "expired")
        _write(job.root, worker, req["request"] + ".admitted", review)
        measured = _measure(job, scope, steps, platform, tree, pins)
        _check(job, scope, steps)
        receipt = dict(version=req["version"], request=req, workerSha256=worker, workerScopeSha256=expected,
                       platformSha256=scope["platformSha256"], resourceWaitMs=waited, **measured)
        if req["version"] == 2:
            receipt["platform"] = scope["platform"]
        result = dict(status="measured", receipt=receipt, evidenceSha256=_digest(receipt))
        verified(result, req, result["evidenceSha256"], worker_scope_sha256=expected)
        _write(job.root, worker, req["request"] + ".result", result)
        return status(job.root, req["request"])


def _number(value, maximum=2**53 - 1):
    return type(value) is int and 0 <= value <= maximum


def _event(item, build):
    _require(type(item) is dict and _number(item.get("durationMs")), "invalid_diagnostics")
    state = item.get("state")
    if state == "timeout":
        _require(set(item) == {"state", "durationMs"}, "invalid_diagnostics")
        return
    fields = {"state", "durationMs", "exit", "stdoutSha256", "stderrSha256", "stdoutBytes", "stderrBytes"}
    _require(set(item) == fields and type(item["exit"]) is int and -127 <= item["exit"] <= 255
             and runner._hex(item["stdoutSha256"]) and runner._hex(item["stderrSha256"])
             and all(_number(item[k], sandbox.MAX_STDOUT + 1) for k in ("stdoutBytes", "stderrBytes")),
             "invalid_diagnostics")
    code = item["exit"]
    zero = ("passed", "invalid_artifact", "wrong_artifact") if build else ("passed", "wrong_output")
    overflow = max(item["stdoutBytes"], item["stderrBytes"]) > sandbox.MAX_STDOUT
    _require((state == "output_limit" and overflow) or (not overflow and (
        state in zero and code == 0 or state == "crashed" or state == "failed" and code > 0)),
        "invalid_diagnostics")


def _steps(receipt):
    names = ["build", *receipt["request"]["suites"]]
    steps = receipt["steps"]
    _require(type(steps) is list and 1 <= len(steps) <= len(names), "invalid_steps")
    for i, step in enumerate(steps):
        _require(type(step) is dict and step.get("name") == names[i] and "state" in step
                 and (step["state"] == "passed" or i == len(steps) - 1), "invalid_steps")
        if "attempts" not in step:
            _event({k: v for k, v in step.items() if k != "name"}, i == 0)
            continue
        tries = step["attempts"]
        _require(i > 0 and set(step) == {"name", "state", "durationMs", "attempts"}
                 and _number(step["durationMs"]) and type(tries) is list and 2 <= len(tries) <= 3,
                 "invalid_retry")
        for event in tries:
            _event(event, False)
        _require(all(t["state"] == "failed" and 1 <= t["exit"] <= 125 for t in tries[:-1])
                 and step["state"] == ("flaky" if tries[-1]["state"] == "passed" else tries[-1]["state"]),
                 "invalid_retry")
    passed = steps[-1]["state"] == "passed"
    _require(receipt["verdict"] == ("pass" if passed else "fail")
             and (not passed or len(steps) == len(names)), "invalid_verdict")
    size, digest = receipt["artifactBytes"], receipt["artifactSha256"]
    built = steps[0]["state"] in ("passed", "wrong_artifact")
    _require(_number(size, sandbox.MAX_ARTIFACT) and
             (size > 0 and runner._hex(digest) if built else size == 0 and digest is None), "invalid_artifact")


def verified(result, request, evidence_sha256, *, worker_scope_sha256=None):
    """Check a receipt against an independently obtained worker witness. A measured failure is valid."""
    _request(request)
    _require(type(result) is dict and set(result) == {"status", "receipt", "evidenceSha256"}
             and result["status"] == "measured" and runner._hex(evidence_sha256)
             and result["evidenceSha256"] == evidence_sha256, "invalid_evidence")
    receipt = result["receipt"]
    fields = {"version", "request", "workerScopeSha256", "workerSha256", "platformSha256", "measuredAt",
              "resourceWaitMs", "verdict", "steps", "artifactSha256", "artifactBytes"}
    if request["version"] == 2:
        fields.add("platform")
        _require(type(receipt) is dict and receipt.get("platform") == request["platform"], "wrong_worker_platform")
    _require(type(receipt) is dict and set(receipt) == fields and type(receipt["version"]) is int
             and receipt["version"] == request["version"] and _request(receipt["request"]) == request
             and all(runner._hex(receipt[k]) for k in ("workerScopeSha256", "workerSha256", "platformSha256"))
             and receipt["workerSha256"] == request["workerSha256"]
             and (worker_scope_sha256 is None or worker_scope_sha256 == receipt["workerScopeSha256"])
             and type(receipt["measuredAt"]) is int and 0 < receipt["measuredAt"] < request["expires"]
             and _number(receipt["resourceWaitMs"]) and _digest(receipt) == evidence_sha256, "changed_receipt")
    _steps(receipt)
    return receipt


def status(root, request_id):
    """Read the original outcome only. An admission never authorizes another execution."""
    worker = _folder(root)
    key = _id(request_id)
    record, outcome = root / (key + ".admitted"), root / (key + ".result")
    if not workspace._exists(record):
        _require(not workspace._exists(outcome), "missing_admission")
        return dict(status="missing")
    if not workspace._exists(outcome):
        return dict(status="unknown")
    review, result = _document(record, 16384), _document(outcome, 32768)
    scope = review["scope"]
    _require(review["scopeSha256"] == _digest(scope) and scope["request"]["request"] == key
             and scope["workerSha256"] == worker, "changed_admission")
    receipt = verified(result, scope["request"], result["evidenceSha256"], worker_scope_sha256=review["scopeSha256"])
    _require(receipt["workerSha256"] == worker and receipt["platformSha256"] == scope["platformSha256"]
             and receipt.get("platform", "linux") == scope.get("platform", "linux"),
             "changed_worker")
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    verbs = parser.add_subparsers(dest="action", required=True)
    for action in ("identity", "plan", "run", "status"):
        cmd = verbs.add_parser(action, allow_abbrev=False)
        cmd.add_argument("--root", type=Path, required=True)
        if action == "status":
            cmd.add_argument("--id", required=True)
        elif action in ("plan", "run"):
            for name in ("request", "snapshot", "recipe"):
                cmd.add_argument("--" + name, type=Path, required=True)
            cmd.add_argument("--slots", type=int, default=1)
            cmd.add_argument("--wait", type=int, default=0)
            if action == "run":
                cmd.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        if args.action == "identity":
            result = dict(workerSha256=identity(args.root), platform=platform_name())
        elif args.action == "status":
            result = status(args.root, args.id)
        else:
            job = Job(args.root, args.request, args.snapshot, args.recipe, args.slots, args.wait)
            result = plan(job) if args.action == "plan" else run(job, args.scope)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, ValueError, RuntimeError, TypeError, KeyError, OverflowError):
        print('{"error":"worker_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return int(args.action in ("status", "run") and result.get("receipt", {}).get("verdict") != "pass")


if __name__ == "__main__":
    raise SystemExit(main())
