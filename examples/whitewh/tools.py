"""Check the local Linux prerequisites of a reviewed WhiteWh recipe without running it."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import stat
import sys
import time
from types import SimpleNamespace

if __name__ == "__main__" and sys.platform != "linux":
    print('{"error":"unsupported_host"}', file=sys.stderr)
    raise SystemExit(2)

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    if sys.platform == "linux":
        import fcntl
        import attention
    import runner
    from runner import ReviewError, _require, sandbox, source
finally:
    sys.path.pop(0)


# Only fixed, operator-facing text can cross the CLI. Never suggest a command.
_MISSING = {
    "bwrap": "Ask for the approved Bubblewrap runtime.",
    "python3": "Ask for the system Python 3 runtime.",
    "as": "Ask for the system assembler.",
    "ld": "Ask for the system linker.",
    "ccache": "Ask for the approved system ccache compiler cache.",
    "node": "Ask for the approved Node.js runtime.",
    "rustc": "Ask for the approved system Rust compiler.",
    "lib": "Ask for a review of the system library directory.",
    "include": "Ask for the system development headers.",
    "libexec": "Ask for a review of the compiler support directory.",
}
_REJECTED = {
    "untrusted_tool": "Have an administrator verify the executable target.",
    "untrusted_system_path": "Have an administrator verify ownership, permissions and type.",
    "unavailable_tool": "Check executable access and the 128 MiB binary limit.",
    "changed_tool": "Check for an ongoing tool update, then repeat the review.",
    "unreadable": "Have an administrator verify the system entry and read access.",
}


def _recipe(path, expected, root):
    _require(runner._hex(expected), "invalid_recipe_digest")
    _require(path.is_absolute() and str(path).isprintable() and len(os.fsencode(path)) <= 1024
             and path.resolve(strict=True) == path, "external_recipe_required")
    parent, pin = path.parent.lstat(), path.lstat()
    _require(stat.S_ISDIR(parent.st_mode) and stat.S_ISREG(pin.st_mode)
             and all(i.st_uid == os.geteuid() and not i.st_mode & 0o077 for i in (parent, pin)),
             "private_recipe_required")
    spec, actual, identity = runner._recipe(SimpleNamespace(recipe=path), root)
    _require(actual == expected, "changed_recipe")
    return spec, identity


def _missing_offer(name):
    return _MISSING.get(name, "Ask for the approved system C or C++ compiler.")


def missing_advice(spec, missing, *, selected=None):
    """Keep recipe positions even when only some suites were selected."""
    suites = spec["suites"]
    positions = [0] + [i for i, s in enumerate(suites, 1) if selected is None or s["name"] in selected]
    steps = [spec["build"], *(suites[i - 1] for i in positions[1:])]
    _require(selected is None or tuple(s["name"] for s in steps[1:]) == tuple(selected), "invalid_prerequisites")
    required, _ = sandbox._requirements(steps)
    allowed = sandbox.TOOLS | {"as", "ld", "bwrap", "ccache"}
    _require(0 < len(missing) <= len(allowed) and len(set(missing)) == len(missing)
             and set(missing) <= allowed.intersection(required), "invalid_prerequisites")
    labels = []
    for name in sorted(missing):
        indexes = required[name]
        suites = [str(positions[i]) for i in indexes if i]
        parts = ["build"] if 0 in indexes else []
        if suites:
            parts.append(("suite " if len(suites) == 1 else "suites ") + ", ".join(suites))
        where = "all steps" if len(indexes) == len(steps) else ", ".join(parts)
        labels.append(f"{name} ({where})")
    offer = (_missing_offer(missing[0]) if len(missing) == 1
             else "Ask your administrator for these system tools.")
    return f"Missing {', '.join(labels)}. {offer}"


def _issue(path, steps, *, runtime=False):
    kind, name = ("runtime" if runtime else "tool"), path.name
    try:
        if runtime:
            sandbox._trusted(path, directory=True)
        else:
            sandbox._binary(path)
        return None
    except FileNotFoundError:
        return dict(kind=kind, name=name, steps=steps, status="missing",
                    offer=_missing_offer(name))
    except (OSError, RuntimeError, ValueError) as error:
        reason = str(error) if isinstance(error, ValueError) and str(error) in _REJECTED else "unreadable"
        return dict(kind=kind, name=name, steps=steps, status="rejected",
                    reason=reason, offer=_REJECTED[reason])


def _inspect(steps):
    """Only the fixed system dependencies of the selected executables."""
    names, roots = sandbox._requirements(steps)
    issues = []
    for name in sorted(names):
        issue = _issue(Path("/usr/bin") / name, names[name])
        if issue:
            issues.append(issue)
    for path in roots:
        issue = _issue(path, roots[path], runtime=True)
        if issue:
            issues.append(issue)
    return dict(status="blocked" if issues else "checked", stepCount=len(steps), issues=issues)


def check(recipe, expected, *, root=None):
    """Check all steps, independent of tickets, Git state or affected-only selection."""
    _require(sys.platform == "linux", "unsupported_host")
    spec, identity = _recipe(recipe, expected, root)
    report = _inspect([spec["build"], *spec["suites"]])
    _require(_recipe(recipe, expected, root)[1] == identity, "changed_recipe")
    return dict(report, recipeSha256=expected, recipeFile=identity)


def prepare_recheck(recipe, report, *, root):
    """Capture only tool selectors under the console's current Build lease.

    The returned check needs no operator, ticket, recipe or project access.
    The caller must revalidate its original lease before publishing results.
    """
    _require(sys.platform == "linux", "unsupported_host")
    spec, identity = _recipe(recipe, report["recipeSha256"], root)
    _require(identity == report["recipeFile"], "changed_recipe")
    steps = [{"argv": [step["argv"][0]]} for step in (spec["build"], *spec["suites"])]
    if spec["build"].get("units", {}).get("backend") == "ccache":
        steps[0]["units"] = {"backend": "ccache"}
    return lambda: _inspect(steps)


class _GateReader:
    """Only the queries used by source.gate. Opening a Host can migrate or expire it."""

    _current = source.session_host.Host._current
    _has = source.session_host.Host._has
    control = source.session_host.Host.control
    unsettled = source.session_host.Host.unsettled
    state_dir = source.session_host.Host.state_dir

    def __init__(self, root, db):
        self.root, self.db = root, db
        self.install = attention.one(db, "SELECT * FROM installation")
        self.generation = self.install["generation"]
        envelope, slots = json.loads(self.install["targets"], object_pairs_hook=runner._unique)
        _require(source.session_host._id(self.generation) and slots
                 and envelope == source.session_host.Host.session_envelope(self.install["program"]),
                 "wrong_installation")

    def active(self, generation):
        if (generation == self.generation and self.install["state"] == "active"
                and time.time() < self.install["expires"]):
            return dict(digest=self.install["digest"])


def _gate_pin(root, ticket, task, attempt, generation, revision):
    """Read the same Build gate as the runner, never the Land or manual gate."""
    _require(root.is_absolute() and root.resolve(strict=True) == root, "noncanonical_operator")
    directory = attention.stamp(root, folder=True)
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        _require(os.path.samestat(os.fstat(fd), root.lstat()), "changed_operator")
        journal = root / "operator.db"
        with attention.snapshot(journal, operator=True) as db:
            host = _GateReader(root, db)
            _require(generation is None or host.generation == generation, "changed_operator")
            _require(host.active(host.generation), "inactive_operator")
            directory_pin = attention.stamp(host.state_dir, folder=True)
            checkpoint = host.state_dir / "checkpoint"
            marker = attention.stamp(host.state_dir / "checkpoint.initialized", private=False)
            with attention.snapshot(checkpoint) as store:
                files = attention.stamp(journal)[:2], attention.stamp(checkpoint, private=False)[:2]
                # source.gate opens a second read-only connection. A WAL file
                # without its sidecars could otherwise cause SQLite to create them.
                with checkpoint.open("rb") as stream:
                    _require(stream.read(20)[18:] == b"\x01\x01", "unsupported_checkpoint")
                team = source.checked_team(store, host.install["program"])
                current = team["gate"]
                _require(current and current["kind"] == "build"
                         and (revision is None or revision == team["revision"]), "stale_gate")
                pin = source.gate(host, current["ticket"] if ticket is None else ticket, measured=True)
                n, ordinal = pin["task"], pin["attempt"]
                _require(pin["ticket"] == current["ticket"] and type(n) is int and 1 <= n <= 64
                         and type(ordinal) is int and 1 <= ordinal <= 10
                         and (task is None or (n, ordinal) == (task, attempt)), "stale_gate")
                row = store.execute("SELECT data FROM task WHERE number=?", (n,)).fetchone()
                item = json.loads(row[0], object_pairs_hook=runner._unique)
                index, stages = item["index"], source.pipeline_stages(team, item)
                _require(type(item["n"]) is int and item["n"] == n and type(index) is int
                         and 1 <= index <= len(stages) and stages[index - 1] == "build", "changed_gate")
                _require(not runner._row(db, pin["ticket"]) and not source._row(db, pin["ticket"]),
                         "already_reserved")
        _require(attention.stamp(root, folder=True) == directory, "changed_operator")
        return pin, directory[:2], directory_pin[:2], marker, files
    finally:
        os.close(fd)


def _offer(root, ticket, task, attempt, recipe, expected, generation=None, revision=None):
    _require(sys.platform == "linux", "unsupported_host")
    try:
        if ticket is None or task is not None or attempt is not None:
            _require(type(task) is int and type(attempt) is int, "invalid_selection")
        _require(revision is None or type(revision) is int and revision > 0, "invalid_selection")
        before = _gate_pin(root, ticket, task, attempt, generation, revision)
        # Release the shared operator lock while hashing the fixed system tools.
        report = check(recipe, expected, root=root)
        pin = before[0]
        _require(_gate_pin(root, pin["ticket"], task, attempt, generation, revision) == before, "changed_gate")
        return dict(report, task=pin["task"], attempt=pin["attempt"])
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError, IndexError, AttributeError,
            OverflowError, source.channel.ProtocolError):
        raise ReviewError("preflight_unavailable") from None


def gate(root, ticket, recipe, expected, *, task=None, attempt=None):
    """Check all recipe steps for an exact, unreserved local Build ticket."""
    runner.validate_ticket(ticket)
    return _offer(root, ticket, task, attempt, recipe, expected)


def current_gate(root, task, attempt, recipe, expected, *, generation=None, revision=None):
    """Queue projection. The current ticket stays private, including on failure."""
    return _offer(root, None, task, attempt, recipe, expected, generation, revision)


class _Parser(argparse.ArgumentParser):
    def error(self, message):
        raise ReviewError("invalid_arguments")


def main(argv=None):
    parser = _Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--recipe", type=Path, action="append", required=True)
    parser.add_argument("--recipe-sha256", action="append", required=True)
    parser.add_argument("--operator", type=Path, action="append", default=[])
    parser.add_argument("--ticket", action="append", default=[])
    try:
        args = parser.parse_args(argv)
        _require(len(args.recipe) == len(args.recipe_sha256) == 1
                 and len(args.operator) == len(args.ticket) <= 1, "invalid_arguments")
        if args.operator:
            result = gate(args.operator[0], args.ticket[0], args.recipe[0], args.recipe_sha256[0])
        else:
            result = check(args.recipe[0], args.recipe_sha256[0])
        output = json.dumps(result, sort_keys=True, separators=(",", ":"))
        _require(len(output) < 4096, "report_limit")
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, ValueError, RuntimeError, TypeError, KeyError):
        print('{"error":"preflight_unavailable"}', file=sys.stderr)
        return 2
    print(output)
    return int(bool(result["issues"]))


if __name__ == "__main__":
    raise SystemExit(main())
