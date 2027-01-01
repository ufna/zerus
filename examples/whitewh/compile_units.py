"""Compile independent C or C++ sources under a single reviewed build deadline.

The runner owns snapshot, gate and cache verification. This module supplies
only private projections and fixed command arguments to its sandbox callback.
"""

from contextlib import ExitStack
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import workspace
    from runner_sandbox import CCACHE, MAX_ARTIFACT, MAX_OBJECT, UNIT_COMPILERS, UNIT_CXX
    from source_archive import ReviewError, _read, _require, _sha, canonical
finally:
    sys.path.pop(0)


MAX_INPUT = 16 << 20


def validate(step):
    """No flags, response files, generated inputs or arbitrary compiler drivers."""
    _require(type(step) is dict and set(step) - {"sha256"} == {"argv", "output", "seconds", "memoryMiB", "units"}
             and type(step["argv"]) is list and len(step["argv"]) == 1 and step["argv"][0] in UNIT_COMPILERS
             and isinstance(step["output"], str) and re.fullmatch("[a-z][a-z0-9_.-]{0,47}", step["output"])
             and step["output"] != "home" and type(step["seconds"]) is int and 1 <= step["seconds"] <= 300
             and type(step["memoryMiB"]) is int and 64 <= step["memoryMiB"] <= 2048, "invalid_units")
    _require(isinstance(step.get("sha256"), str) and re.fullmatch("[0-9a-f]{64}", step["sha256"]),
             "output_pin_required")
    spec = step["units"]
    _require(type(spec) is dict and set(spec) - {"backend"} == {"sources", "headers", "cacheSeconds"}
             and ("backend" not in spec or spec["backend"] == "ccache")
             and type(spec["cacheSeconds"]) is int and 1 <= spec["cacheSeconds"] <= 86400
             and type(spec["sources"]) is list and 2 <= len(spec["sources"]) <= 8
             and type(spec["headers"]) is list and len(spec["headers"]) <= 64, "invalid_units")
    names = []
    cxx = step["argv"][0] in UNIT_CXX
    for key, suffix in (("sources", (".cc", ".cpp", ".cxx") if cxx else ".c"),
                        ("headers", (".h", ".hh", ".hpp", ".hxx") if cxx else ".h")):
        for name in spec[key]:
            _require(isinstance(name, str) and name.endswith(suffix) and len(name) <= 256
                     and name.count("/") < 32
                     and all(re.fullmatch("[a-zA-Z0-9_][a-zA-Z0-9_.-]*", part)
                             for part in name.split("/")), "invalid_unit_path")
            names.append((name,))
    _require(len(set(names)) == len(names), "invalid_unit_path")
    workspace._paths(names)


def _compile(step, index):
    name = step["units"]["sources"][index]
    output = f"unit{index}.o"
    prefix = [CCACHE] if step["units"].get("backend") == "ccache" else []
    return [*prefix, *step["argv"], "-I/src", "-c", "/src/" + name, "-o", "/tmp/" + output], output


def identifiers(step, entries, *, candidates=False):
    """Hash the complete visible namespace of each compiler invocation."""
    validate(step)
    spec = step["units"]
    names = set(spec["sources"] + spec["headers"])
    pins = {}
    size = 0
    for name, mode, oid, length in entries:
        if name not in names:
            continue
        _require(name not in pins and type(mode) is int and mode in (0o644, 0o755)
                 and isinstance(oid, bytes) and re.fullmatch(b"[a-f0-9]{40}|[a-f0-9]{64}", oid)
                 and type(length) is int and length >= 0, "invalid_unit_entry")
        size += length
        pins[name] = [name, mode, oid.decode("ascii"), length]
    _require(pins.keys() == names and len({len(v[2]) for v in pins.values()}) == 1, "invalid_unit_entry")
    _require(size <= MAX_INPUT, "unit_input_limit")
    headers = [pins[name] for name in spec["headers"]]
    if candidates:
        # Candidates require the same source and header namespace. Only the
        # live preprocessor can determine if changed headers permit a hit.
        _require(spec.get("backend") == "ccache", "invalid_units")
        headers = [pin[:2] for pin in headers]
    return [_sha(canonical(["whitewh.c-unit/1", spec, i, _compile(step, i)[0], pins[name], headers]))
            for i, name in enumerate(spec["sources"])]


def _inputs(tree, names):
    """The runner supplies a private, already materialized and pinned Git snapshot."""
    data = {}
    remaining = MAX_INPUT
    for name in names:
        *parents, leaf = name.split("/")
        try:
            with ExitStack() as stack:
                folder = None
                for part in [tree, *parents]:
                    folder = os.open(part, workspace.DIRECTORY, dir_fd=folder)
                    stack.callback(os.close, folder)
                pin = os.stat(leaf, dir_fd=folder, follow_symlinks=False)
                before, mode = workspace._stamp(pin), stat.S_IMODE(pin.st_mode)
                _require(mode in (0o644, 0o755) and pin.st_size <= remaining, "invalid_unit_input")
                fd = os.open(leaf, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
                with os.fdopen(fd, "rb") as stream:
                    _require(workspace._stamp(os.fstat(fd)) == before, "changed_unit_input")
                    raw = stream.read(pin.st_size + 1)
                    end = os.stat(leaf, dir_fd=folder, follow_symlinks=False)
                    _require(len(raw) == pin.st_size and workspace._stamp(end) == before, "changed_unit_input")
        except OSError:
            raise ReviewError("invalid_unit_input") from None
        remaining -= len(raw)
        data[name] = mode, raw
    return data


def _pin(path):
    try:
        info = path.lstat()
    except OSError:
        raise ReviewError("changed_projection") from None
    return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_ctime_ns


def _invoke(step, files, argv, output, deadline, invoke, seed, clock):
    # Build every view from scratch. Never mount the repository, sibling
    # units, mutable cache or source tree in the linker.
    with tempfile.TemporaryDirectory(prefix="whitewh-unit-", dir="/tmp") as scratch:
        folder = Path(scratch) / "source"
        parents, pins = {folder}, {}
        for name, (mode, raw) in files.items():
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            parents.update(p for p in path.parents if p.is_relative_to(folder))
            with path.open("xb") as stream:
                stream.write(raw)
            path.chmod(mode)
            os.utime(path, (1, 1))
            _require(_read(path, len(raw)) == raw, "changed_projection")
            pins[path] = _pin(path)
        for directory in parents:
            directory.chmod(0o755)
            os.utime(directory, (1, 1))
            pins[directory] = _pin(directory)
        partial = dict(argv=argv, output=output, seconds=step["seconds"], memoryMiB=step["memoryMiB"])
        if argv[0] == CCACHE:
            partial["ccache"] = seed
        if clock() >= deadline:
            return dict(state="timeout"), b""
        result, raw = invoke(folder, partial, deadline)
        _require(all(_pin(path) == old for path, old in pins.items()), "changed_projection")
        if result["state"] == "passed" and clock() >= deadline:
            return dict(state="timeout"), b""
        return result, raw


def build(step, tree, cached, invoke, *, clock=None):
    """Link every time. The ordinary runner checks the final approved digest."""
    clock = clock or time.monotonic
    started = clock()
    validate(step)
    deadline = started + step["seconds"]
    sources, headers = (step["units"][key] for key in ("sources", "headers"))
    _require(type(cached) is dict and all(type(i) is int and 0 <= i < len(sources)
             and type(raw) is bytes and 0 < len(raw) <= MAX_OBJECT for i, raw in cached.items()),
             "invalid_cached_unit")
    data = _inputs(tree, headers + sources)
    shared = {name: data[name] for name in headers}
    objects, links = {}, {}

    def run(files, argv, output, limit, seed=b""):
        result, raw = _invoke(step, files, argv, output, deadline, invoke, seed, clock)
        if result["state"] == "passed" and not (type(raw) is bytes and 0 < len(raw) <= limit):
            result = dict(result, state="invalid_artifact")
        return dict(result, durationMs=int(1000 * (clock() - started))), raw

    for i, name in enumerate(sources):
        argv, output = _compile(step, i)
        if i in cached and argv[0] != CCACHE:
            raw = cached[i]
        else:
            result, raw = run({name: data[name], **shared}, argv, output, MAX_OBJECT, cached.get(i, b""))
            if result["state"] != "passed":
                return result, b"", {}
        objects[i] = raw
        links[output] = 0o644, raw
    argv = [*step["argv"], *("/src/" + obj for obj in links), "-o", "/tmp/" + step["output"]]
    result, raw = run(links, argv, step["output"], MAX_ARTIFACT)
    return (result, raw, objects) if result["state"] == "passed" else (result, b"", {})
