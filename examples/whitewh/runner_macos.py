"""Offline macOS measurements for the installed tools and the independent worker."""

import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import subprocess
import sys
import tempfile
import time

from runner import ReviewError, sandbox


EXECUTOR = Path("/usr/bin/sandbox-exec")
DYLD = Path("/System/Library/Sandbox/Profiles/dyld-support.sb")
DEVELOPERS = (Path("/Applications/Xcode.app/Contents/Developer"), Path("/Library/Developer/CommandLineTools"))
COMPILERS = ("/usr/bin/cc", "/usr/bin/clang")

# All paths are parameters. No process-fork, IPC, networking, signal or
# general write permission. Even the compiler and linker run separately.
PROFILE = f"""
(version 1)
(deny default (with no-log))
(import "{DYLD}")
(allow process-exec (literal (param "TOOL")))
(allow file-read* file-map-executable
    (literal (param "TOOL"))
    (subpath "/usr/lib") (subpath "/System/Library"))
(allow file-read* (literal "/dev/null") (literal "/dev/urandom")
    (subpath (param "SOURCE")) (subpath (param "SCRATCH")))
"""
PYTHON = '(allow file-read* file-map-executable (subpath (param "PYTHON")))\n'
COMPILER = """
(allow file-read* file-map-executable (subpath (param "TOOLCHAIN")))
(allow file-read* (subpath (param "SDK")))
(allow sysctl-read (sysctl-name-prefix "hw.") (sysctl-name "kern.osrelease"))
"""
WRITER = """
(allow file-write-data file-write-create file-write-mode
    (require-all (vnode-type REGULAR-FILE) (literal (param "OUTPUT"))))
"""
READER = '(allow file-read* (literal (param "ARTIFACT")))\n'

# Use a private sentinel, never a real user file. The same profile must
# both execute a command and deny these operations before admission.
PROBE = """
import os, socket, sys
from pathlib import Path
assert Path('input').read_bytes() == b'fixture'
def denied(action):
    try:
        action()
    except PermissionError:
        return
    raise RuntimeError()
denied(lambda: Path('../private').read_bytes())
denied(lambda: Path('input').write_bytes(b'changed'))
denied(lambda: Path(os.environ['TMPDIR'], 'other').write_bytes(b'outside'))
denied(lambda: socket.socket().bind(('127.0.0.1', 0)))
def child():
    if not os.fork():
        os._exit(1)
denied(child)
Path(sys.argv[1]).write_bytes(b'ready')
"""


def _validate(step):
    tool, *args = step["argv"]
    output = step.get("output")
    if "output" in step and (type(output) is not str or not re.fullmatch(r"[a-z][a-z0-9_.-]{0,47}", output)
                             or output == "home"):
        raise ReviewError("unsupported_macos_step")
    if tool == "/usr/bin/python3" and len(args) >= 2 and args[0] == "-ISB":
        return
    if tool == "/artifact" and output is None:
        return
    if (tool in COMPILERS and output and len(args) >= 3 and args[-2:] == ["-o", "/tmp/" + output]
            and re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_./-]*\.c", args[-3])
            and all(part not in ("", ".", "..") for part in args[-3].split("/"))
            and all(re.fullmatch(r"-O[0123s]|-W(all|extra|error)|-std=c(99|11|17)", arg) for arg in args[:-3])):
        return
    raise ReviewError("unsupported_macos_step")


def toolchain(steps):
    """Use only canonical Apple tools. The launcher and Xcode selection never run in a guest."""
    if sys.platform != "darwin" or sys.version_info < (3, 9):
        raise ReviewError("unsupported_host")
    for step in steps:
        _validate(step)
    runtime = Path(sys.base_prefix)
    version = f"{sys.version_info.major}.{sys.version_info.minor}"
    suffix = "Library/Frameworks/Python3.framework/Versions/" + version
    if runtime not in (root / suffix for root in DEVELOPERS):
        raise ReviewError("apple_python_required")
    python = runtime / "Resources/Python.app/Contents/MacOS/Python"
    paths = dict(python=python, executor=EXECUTOR)
    roots = dict(python=runtime, system=Path("/System/Library"), libraries=Path("/usr/lib"))
    machine = os.uname().machine
    sdk_version = None
    if steps[0]["argv"][0] in COMPILERS:
        dev = runtime.parents[4]
        if dev == DEVELOPERS[0]:
            compiler = dev / "Toolchains/XcodeDefault.xctoolchain/usr"
            sdk = dev / "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
        else:
            compiler, sdk = dev / "usr", dev / "SDKs/MacOSX.sdk"
        paths.update(clang=compiler / "bin/clang", ld=compiler / "bin/ld")
        roots.update(toolchain=compiler, sdk=sdk)
        if machine not in ("arm64", "x86_64"):
            raise ReviewError("unsupported_architecture")
    if any(p.resolve(strict=True) != p for p in (*paths.values(), *roots.values(), DYLD)):
        raise ReviewError("untrusted_system_path")
    stamps = {}
    for key, path in roots.items():
        info = sandbox._trusted(path, directory=True)
        stamps[key] = [str(path), info.st_dev, info.st_ino, info.st_ctime_ns]
    if "sdk" in roots:
        settings = roots["sdk"] / "SDKSettings.json"
        if sandbox._trusted(settings).st_size > 1 << 20:
            raise ReviewError("unsupported_sdk")
        sdk_version = json.loads(settings.read_bytes())["Version"]
        if not re.fullmatch(r"\d{1,2}\.\d{1,2}(\.\d{1,2})?", sdk_version):
            raise ReviewError("unsupported_sdk")
    if sandbox._trusted(DYLD).st_size > 1 << 20:
        raise ReviewError("unsupported_sandbox")
    tools = {name: [str(path), sandbox.fingerprint(path)] for name, path in paths.items()}
    return dict(tools=tools, runtime=stamps, machine=machine, kernel=os.uname().release, missing=[],
                sdkVersion=sdk_version, dyldSha256=hashlib.sha256(DYLD.read_bytes()).hexdigest())


def _commands(platform, step, scratch, artifact):
    tool, *args = step["argv"]
    tools, runtime = platform["tools"], platform["runtime"]
    output = scratch / step["output"] if "output" in step else None
    if tool in COMPILERS:
        # The reviewed, single-source cc recipe is implemented as two
        # direct invocations so neither tool has to start subprocesses.
        sdk = runtime["sdk"][0]
        obj = str(scratch / ".input.o")
        yield [tools["clang"][0], "-fintegrated-cc1", "-mmacosx-version-min=11.0", "-isysroot", sdk,
               "-c", *args[:-2], "-o", obj], obj
        yield [tools["ld"][0], "-dynamic", "-arch", platform["machine"], "-platform_version", "macos",
               "11.0", platform["sdkVersion"], "-syslibroot", sdk, "-o", str(output), obj, "-lSystem"], output
    else:
        paths = {"/artifact": str(artifact)} if artifact else {}
        if output:
            paths["/tmp/" + step["output"]] = str(output)
        executable = str(artifact) if tool == "/artifact" else tools["python"][0]
        yield [executable, *(paths.get(arg, arg) for arg in args)], output


def _command(platform, argv, source, scratch, artifact, output):
    params = dict(TOOL=argv[0], SOURCE=source, SCRATCH=scratch)
    profile = PROFILE
    if argv[0] == platform["tools"]["python"][0]:
        params["PYTHON"] = platform["runtime"]["python"][0]
        profile += PYTHON
    elif output:
        params.update(TOOLCHAIN=platform["runtime"]["toolchain"][0], SDK=platform["runtime"]["sdk"][0])
        profile += COMPILER
    if artifact:
        params["ARTIFACT"] = artifact
        profile += READER
    if output:
        params["OUTPUT"] = output
        profile += WRITER
    args = [str(EXECUTOR)]
    for name, value in params.items():
        args.extend(("-D", f"{name}={value}"))
    return [*args, "-p", profile, *argv]


def _resident(pid):
    # PROC_PIDTASKINFO begins with two uint64_t fields, virtual and resident bytes.
    info = (ctypes.c_uint64 * 12)()
    count = ctypes.CDLL(None).proc_pidinfo(pid, 4, 0, ctypes.byref(info), ctypes.sizeof(info))
    return info[1] if count == ctypes.sizeof(info) else None


def _run(command, source, env, step, out, err, end, owner):
    """Bound both pipes and elapsed time, sample RSS and check Darwin's peak bytes at exit."""
    import resource

    def limits():
        os.umask(0o077)
        for limit, value in ((resource.RLIMIT_CORE, 0), (resource.RLIMIT_NOFILE, 128),
                             (resource.RLIMIT_FSIZE, sandbox.MAX_ARTIFACT), (resource.RLIMIT_CPU, step["seconds"] + 1)):
            resource.setrlimit(limit, (value, value))

    if time.monotonic() >= end or os.getppid() != owner:
        raise TimeoutError
    memory = step["memoryMiB"] << 20
    missing_since = None
    with subprocess.Popen(command, cwd=source, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, preexec_fn=limits) as child:
        try:
            with selectors.DefaultSelector() as streams:
                streams.register(child.stdout, selectors.EVENT_READ, out)
                streams.register(child.stderr, selectors.EVENT_READ, err)
                while streams.get_map() or child.returncode is None:
                    remaining = end - time.monotonic()
                    if remaining <= 0 or os.getppid() != owner:
                        raise TimeoutError
                    if child.returncode is None:
                        resident = _resident(child.pid)
                        pid, status, usage = os.wait4(child.pid, os.WNOHANG)
                        if pid:
                            child.returncode = os.waitstatus_to_exitcode(status)
                            if usage.ru_maxrss > memory:
                                return child.returncode, False, True
                        elif resident is None:
                            # The task may disappear just before wait4 can reap it.
                            # Never accept a missing sample without the exit peak.
                            missing_since = missing_since or time.monotonic()
                            if time.monotonic() - missing_since > 0.05:
                                raise ReviewError("memory_check_unavailable")
                        elif resident > memory:
                            child.kill()
                            return child.wait(), False, True
                        else:
                            missing_since = None
                    for key, _ in streams.select(min(0.02, remaining)):
                        chunk = os.read(key.fd, min(65536, sandbox.MAX_STDOUT + 1 - len(key.data)))
                        if not chunk:
                            streams.unregister(key.fd)
                        key.data.extend(chunk)
                        if len(key.data) > sandbox.MAX_STDOUT:
                            child.kill()
                            return child.wait(), True, False
                return child.returncode, False, False
        finally:
            if child.returncode is None:
                child.kill()


def _monitor():
    """Own and reap the sandbox process even if the invoking operator exits abruptly."""
    if sys.platform != "darwin":
        raise ReviewError("unsupported_host")
    owner, platform, source, step, artifact, probe, remaining, until = json.loads(sys.stdin.buffer.read(262145))
    # The operator and this interpreter can have different monotonic origins.
    # Charge startup against the budget and never extend it on a wall clock change.
    end = time.monotonic() + min(remaining, until - time.time(), step["seconds"])
    if source is not None:
        source = Path(source)
    if artifact is not None:
        artifact = Path(artifact)
    try:
        with tempfile.TemporaryDirectory(prefix="whitewh-step-", dir="/private/tmp") as tmp:
            root = Path(tmp)
            scratch = root / "tmp"
            scratch.mkdir()
            if probe:
                source = root / "src"
                source.mkdir()
                (source / "input").write_bytes(b"fixture")
                (root / "private").write_bytes(b"hidden")
            env = dict(PATH="/usr/bin:/bin", HOME=str(root / "home"), TMPDIR=str(scratch), LC_ALL="C",
                       TZ="UTC", SOURCE_DATE_EPOCH="1", PYTHONNOUSERSITE="1", PYTHONDONTWRITEBYTECODE="1")
            out, err = bytearray(), bytearray()
            for argv, output in _commands(platform, step, scratch, artifact):
                command = _command(platform, argv, source, scratch, artifact, output)
                code, overflow, exhausted = _run(command, source, env, step, out, err, end, owner)
                if code or overflow or exhausted:
                    break
            row, data = sandbox.outcome(step, out, err, overflow, code, scratch)
            if exhausted:
                # The process can exit before the sampler detects a short
                # peak. Preserve its actual exit while failing the step.
                row["state"], data = "crashed", b""
    except TimeoutError:
        row, data = dict(state="timeout"), b""
    sys.stdout.buffer.write(json.dumps(row).encode() + b"\n" + data)


def execute(platform, source=None, step=None, artifact=None, *, deadline=None, check=False):
    if sys.platform != "darwin" or platform["missing"]:
        raise ReviewError("sandbox_unavailable")
    started = time.monotonic()
    probe = step is None
    if check:
        # A committed check reads its source only. Never grant a writable
        # artifact or translate its arguments as build output paths.
        if (probe or source is None or artifact is not None or "output" in step
                or step["argv"][:2] != ["/usr/bin/python3", "-ISB"]):
            raise ReviewError("invalid_macos_inputs")
    elif probe:
        step = dict(argv=["/usr/bin/python3", "-ISB", "-c", PROBE, "/tmp/result"],
                    seconds=5, memoryMiB=128, output="result")
    elif source is None or ("output" in step) != (artifact is None):
        raise ReviewError("invalid_macos_inputs")
    _validate(step)
    end = started + step["seconds"]
    if deadline is not None:
        end = min(end, deadline)
    try:
        # sandbox-exec denies fork. The only possible project process is
        # the monitor's own child. Keep both in a private session outside
        # the desktop helper group so its teardown cannot remove the timer.
        python = Path(sys.base_prefix) / "Resources/Python.app/Contents/MacOS/Python"
        if str(python) != platform["tools"]["python"][0]:
            raise ReviewError("apple_python_required")
        command = [str(python), "-ISB", "-c",
                   "import sys; sys.path.insert(0,sys.argv[1]); import runner_macos; runner_macos._monitor()",
                   str(Path(__file__).resolve().parent)]
        remaining = end - time.monotonic()
        request = [os.getpid(), platform, source and str(source), step, artifact and str(artifact),
                   probe, remaining, time.time() + remaining]
        payload = json.dumps(request, ensure_ascii=False, allow_nan=False).encode()
        if len(payload) > 262144:
            raise ReviewError("invalid_macos_inputs")
        with subprocess.Popen(command, cwd="/usr/bin", env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              start_new_session=True) as monitor:
            reply, _ = monitor.communicate(payload)
        header, separator, data = reply.partition(b"\n")
        if monitor.returncode or not separator or len(header) > 1024 or len(data) > sandbox.MAX_ARTIFACT:
            raise ReviewError("sandbox_unavailable")
        row = json.loads(header)
        if probe:
            if row["state"] != "passed" or data != b"ready":
                raise ReviewError("sandbox_unavailable")
            return
    except (OSError, ValueError, subprocess.SubprocessError):
        raise ReviewError("sandbox_unavailable") from None
    row["durationMs"] = int(1000 * (time.monotonic() - started))
    return row, data
