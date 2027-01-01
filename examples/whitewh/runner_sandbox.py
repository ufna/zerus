"""One offline Linux sandbox per approved build or test. No host command mode."""

import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import stat
import subprocess
import sys
import time


COMPILERS = {"cc", "gcc", "c++", "g++", "clang", "clang++"}
TOOLS = COMPILERS | {"python3", "rustc", "node"}
MAX_ARTIFACT = 16 << 20
MAX_STDOUT = 1 << 20
LIBRARIES = Path("/usr/lib")
CRASH_SIGNS = (b"AddressSanitizer", b"LeakSanitizer", b"UndefinedBehaviorSanitizer",
               b"heap corruption", b"HEAP CORRUPTION", b"Segmentation fault", b"core dumped")


def _trusted(path, directory=False):
    info = path.lstat()
    if (info.st_uid or info.st_mode & 0o6022 or
            not (stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode))):
        raise ValueError("untrusted_system_path")
    return info


def _binary(path):
    target = path.resolve(strict=True)
    if target.parent != Path("/usr/bin") and LIBRARIES not in target.parents:
        raise ValueError("untrusted_tool")
    return fingerprint(target)


def fingerprint(target):
    info = _trusted(target)
    if not os.access(target, os.X_OK) or not 0 < info.st_size <= 128 << 20:
        raise ValueError("unavailable_tool")
    digest = hashlib.sha256()
    with target.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
            if stream.tell() > info.st_size:
                raise ValueError("changed_tool")
        if stream.tell() != info.st_size or target.stat().st_ctime_ns != info.st_ctime_ns:
            raise ValueError("changed_tool")
    return digest.hexdigest()


def _requirements(steps):
    """One dependency map for the runner and advisory preflight, in recipe order."""
    names, compiling, every = {}, [], []
    for index, step in enumerate(steps):
        every.append(index)
        command = step["argv"][0]
        if command == "/artifact":
            continue
        name = Path(command).name
        names.setdefault(name, []).append(index)
        if name in COMPILERS or name == "rustc":
            compiling.append(index)
    roots = {LIBRARIES: every}
    if compiling:
        roots[Path("/usr/include")] = compiling
        if Path("/usr/libexec").is_dir():
            roots[Path("/usr/libexec")] = compiling
        names.update({"as": compiling, "ld": compiling})
    names.update({"bwrap": every, "python3": every})
    return names, roots


def toolchain(steps):
    """Direct executables plus the local OS runtime generation used by this recipe."""
    names, roots = _requirements(steps)
    tools, missing = {}, []
    for name in sorted(names):
        try:
            tools[name] = _binary(Path("/usr/bin") / name)
        except FileNotFoundError:
            missing.append(name)
    runtime = {}
    for path in roots:
        info = _trusted(path, directory=True)
        runtime[str(path)] = [info.st_dev, info.st_ino, info.st_ctime_ns]
    return dict(tools=tools, runtime=runtime, machine=os.uname().machine,
                kernel=os.uname().release, missing=missing)


def _command(platform, source, artifact, assets=None):
    multiarch = "usr/lib/x86_64-linux-gnu"
    lib64 = multiarch if Path("/" + multiarch, "ld-linux-x86-64.so.2").is_file() else "usr/lib"
    cmd = ["/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns",
           "--new-session", "--die-with-parent", "--cap-drop", "ALL", "--clearenv",
           "--hostname", "whitewh", "--symlink", "usr/lib", "/lib", "--symlink", lib64, "/lib64",
           "--symlink", "usr/bin", "/bin", "--dev-bind", "/dev/null", "/dev/null",
           "--size", str(64 << 20), "--tmpfs", "/tmp"]
    for root in platform["runtime"]:
        cmd += ["--ro-bind", root, root]
    for name in platform["tools"]:
        if name != "bwrap":
            tool = "/usr/bin/" + name
            cmd += ["--ro-bind", tool, tool]
    if source is not None:
        cmd += ["--ro-bind", str(source), "/src"]
    if artifact is not None:
        cmd += ["--ro-bind", str(artifact), "/artifact"]
    for path, fd in (assets or {}).items():
        os.lseek(fd, 0, os.SEEK_SET)
        cmd += ["--perms", "0400", "--ro-bind-data", str(fd), "/assets/" + path]
    return cmd + ["--ro-bind", str(Path(__file__).resolve()), "/guardian.py",
                  "--remount-ro", "/", "--chdir", "/src" if source else "/tmp",
                  "/usr/bin/python3", "-ISB", "-c",
                  "import runpy; runpy.run_path('/guardian.py')['_inside']()"]


def _output(process):
    """Drain both pipes concurrently. Nothing printed by a command crosses the sandbox."""
    out, err = bytearray(), bytearray()
    with selectors.DefaultSelector() as streams:
        streams.register(process.stdout, selectors.EVENT_READ, out)
        streams.register(process.stderr, selectors.EVENT_READ, err)
        while streams.get_map():
            for key, _ in streams.select():
                data = os.read(key.fd, min(65536, MAX_STDOUT + 1 - len(key.data)))
                if not data:
                    streams.unregister(key.fd)
                key.data.extend(data)
                if len(key.data) > MAX_STDOUT:
                    process.kill()
                    return out, err, True
    return out, err, False


def _inside():
    """Invoked only by the fixed isolated interpreter. The project has no receipt channel."""
    import resource

    request = json.load(sys.stdin)
    if not request:
        sys.stdout.buffer.write(b"ready")
        return
    for limit, value in ((resource.RLIMIT_CORE, 0), (resource.RLIMIT_NOFILE, 128),
                         (resource.RLIMIT_NPROC, 64), (resource.RLIMIT_FSIZE, MAX_ARTIFACT),
                         (resource.RLIMIT_CPU, request["seconds"] + 1),
                         (resource.RLIMIT_AS, request["memoryMiB"] << 20)):
        resource.setrlimit(limit, (value, value))
    os.umask(0o077)
    os.mkdir("/tmp/home")
    environment = dict(PATH="/usr/bin:/bin", HOME="/tmp/home", TMPDIR="/tmp", LC_ALL="C",
                       TZ="UTC", SOURCE_DATE_EPOCH="1", PYTHONHASHSEED="0",
                       PYTHONNOUSERSITE="1", PYTHONDONTWRITEBYTECODE="1")
    with subprocess.Popen(request["argv"], env=environment, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, close_fds=True) as process:
        output, error, overflow = _output(process)
        code = process.wait()
    summary, artifact = outcome(request, output, error, overflow, code, Path("/tmp"))
    sys.stdout.buffer.write(json.dumps(summary).encode() + b"\n" + artifact)


def outcome(request, output, error, overflow, code, scratch):
    """Apply identical verdict, output and artifact checks on both worker platforms."""
    # A successful compilation may just print the sanitizers it enabled.
    # Actual reports remain fatal even when a wrapper swallowed the exit.
    fatal = (b"ERROR: AddressSanitizer:", b"AddressSanitizer:DEADLYSIGNAL",
             b"ERROR: LeakSanitizer:", b"SUMMARY: UndefinedBehaviorSanitizer:")
    crash = code < 0 or 129 <= code <= 159 or any(s in output or s in error for s in (CRASH_SIGNS if code else fatal))
    state = "output_limit" if overflow else "crashed" if crash else "failed" if code else "passed"
    digest = hashlib.sha256(output).hexdigest()
    if state == "passed" and request.get("stdoutSha256", digest) != digest:
        state = "wrong_output"
    artifact = b""
    if state == "passed" and "output" in request:
        try:
            name = str(scratch) + "/" + request["output"]
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
            with os.fdopen(fd, "rb") as stream:
                info = os.fstat(fd)
                if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= MAX_ARTIFACT:
                    raise ValueError()
                artifact = stream.read(info.st_size + 1)
                if len(artifact) != info.st_size or os.fstat(fd).st_ctime_ns != info.st_ctime_ns:
                    raise ValueError()
        except (ValueError, OSError):
            artifact = b""
            state = "invalid_artifact"
    summary = dict(state=state, exit=code, stdoutSha256=digest, stdoutBytes=len(output),
                   stderrSha256=hashlib.sha256(error).hexdigest(), stderrBytes=len(error))
    return summary, artifact


def _with_assets(command, data, assets, limit, timeout):
    """Only sealed assets pass through. The ordinary Git helper cannot pass file descriptors."""
    from review_git import ReviewError

    deadline = time.monotonic() + timeout
    result = bytearray()
    with os.fdopen(os.memfd_create("whitewh-request"), "w+b") as request:
        request.write(data)
        request.seek(0)
        with subprocess.Popen(command, cwd="/", env={"LC_ALL": "C"}, stdin=request, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, pass_fds=tuple(assets.values())) as process:
            try:
                with selectors.DefaultSelector() as streams:
                    streams.register(process.stdout, selectors.EVENT_READ)
                    while True:
                        remaining = deadline - time.monotonic()
                        if remaining <= 0 or not streams.select(remaining):
                            raise ReviewError("asset_timeout")
                        chunk = os.read(process.stdout.fileno(), min(65536, limit + 1 - len(result)))
                        if not chunk:
                            break
                        result.extend(chunk)
                        if len(result) > limit:
                            raise ReviewError("invalid_sandbox_reply")
                if process.wait(timeout=deadline - time.monotonic()):
                    raise ReviewError("sandbox_unavailable")
            except subprocess.TimeoutExpired:
                raise ReviewError("asset_timeout") from None
            finally:
                if process.poll() is None:
                    process.kill()
    return bytes(result)


def execute(platform, source=None, step=None, artifact=None, *, deadline=None, assets=None):
    """The host bounds all I/O and lifetime, including startup and orphaned writers."""
    from review_git import ReviewError, run_bounded

    if sys.platform != "linux" or platform["missing"]:
        raise ReviewError("sandbox_unavailable")
    started = time.monotonic()
    timeout = step["seconds"] if step else 5
    if deadline is not None:
        timeout = min(timeout, deadline - started)
        if timeout <= 0:
            return dict(state="timeout", durationMs=0), b""
    try:
        command = _command(platform, source, artifact, assets)
        data, limit = json.dumps(step).encode(), MAX_ARTIFACT + 512
        if assets:
            response = _with_assets(command, data, assets, limit, timeout)
        else:
            response = run_bounded("/", command, {"LC_ALL": "C"}, data, limit, timeout)
    except ReviewError as error:
        if step and str(error) in ("git_timeout", "asset_timeout"):
            return dict(state="timeout", durationMs=int(1000 * (time.monotonic() - started))), b""
        raise ReviewError("sandbox_unavailable") from None
    if not step:
        if response != b"ready":
            raise ReviewError("sandbox_unavailable")
        return
    header, separator, data = response.partition(b"\n")
    if not separator or len(header) > 512 or len(data) > MAX_ARTIFACT:
        raise ReviewError("invalid_sandbox_reply")
    row = json.loads(header)
    if (not isinstance(row, dict) or set(row) != {"state", "exit", "stdoutSha256", "stderrSha256",
                                                  "stdoutBytes", "stderrBytes"}
            or type(row["exit"]) is not int
            or not all(type(row[k]) is str and re.fullmatch("[0-9a-f]{64}", row[k])
                       for k in ("stdoutSha256", "stderrSha256"))
            or not all(type(row[k]) is int and 0 <= row[k] <= MAX_STDOUT + 1
                       for k in ("stdoutBytes", "stderrBytes"))
            or row["state"] not in ("passed", "failed", "crashed", "output_limit", "wrong_output", "invalid_artifact")
            or (row["state"] == "passed" and (row["exit"] != 0 or bool(data) != ("output" in step)))):
        raise ReviewError("invalid_sandbox_reply")
    row["durationMs"] = int(1000 * (time.monotonic() - started))
    return row, data
