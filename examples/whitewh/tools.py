"""Check the local Linux prerequisites of a reviewed WhiteWh recipe without running it."""

import argparse
import json
import os
from pathlib import Path
import stat
import sys
from types import SimpleNamespace

if __name__ == "__main__" and sys.platform != "linux":
    print('{"error":"unsupported_host"}', file=sys.stderr)
    raise SystemExit(2)

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import runner
    from runner import ReviewError, _require, sandbox
finally:
    sys.path.pop(0)


# Only fixed, operator-facing text can cross the CLI. Never suggest a command.
_MISSING = {
    "bwrap": "Ask for the approved Bubblewrap runtime.",
    "python3": "Ask for the system Python 3 runtime.",
    "as": "Ask for the system assembler.",
    "ld": "Ask for the system linker.",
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


def _recipe(path, expected):
    _require(runner._hex(expected), "invalid_recipe_digest")
    _require(path.is_absolute() and str(path).isprintable() and len(os.fsencode(path)) <= 1024
             and path.resolve(strict=True) == path, "external_recipe_required")
    parent, pin = path.parent.lstat(), path.lstat()
    _require(stat.S_ISDIR(parent.st_mode) and stat.S_ISREG(pin.st_mode)
             and all(i.st_uid == os.geteuid() and not i.st_mode & 0o077 for i in (parent, pin)),
             "private_recipe_required")
    # No operator exists yet in some preflights. The real plan checks its own root.
    spec, actual, identity = runner._recipe(SimpleNamespace(recipe=path), None)
    _require(actual == expected, "changed_recipe")
    return spec, identity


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
                    offer=_MISSING.get(name, "Ask for the approved system C or C++ compiler."))
    except (OSError, RuntimeError, ValueError) as error:
        reason = str(error) if isinstance(error, ValueError) and str(error) in _REJECTED else "unreadable"
        return dict(kind=kind, name=name, steps=steps, status="rejected",
                    reason=reason, offer=_REJECTED[reason])


def check(recipe, expected):
    """Check all steps, independent of tickets, Git state or affected-only selection."""
    _require(sys.platform == "linux", "unsupported_host")
    spec, identity = _recipe(recipe, expected)
    steps = [spec["build"], *spec["suites"]]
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
    _require(_recipe(recipe, expected)[1] == identity, "changed_recipe")
    return dict(status="blocked" if issues else "checked", recipeSha256=expected,
                recipeFile=identity, stepCount=len(steps), issues=issues)


class _Parser(argparse.ArgumentParser):
    def error(self, message):
        raise ReviewError("invalid_arguments")


def main(argv=None):
    parser = _Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--recipe", type=Path, action="append", required=True)
    parser.add_argument("--recipe-sha256", action="append", required=True)
    try:
        args = parser.parse_args(argv)
        _require(len(args.recipe) == len(args.recipe_sha256) == 1, "invalid_arguments")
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
