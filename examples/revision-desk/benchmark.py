"""Measure local Git object availability without moving any project branch."""

import argparse
import hashlib
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace

if __name__ == "__main__":
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from git_review import run
from review_git import ReviewError, git, repository


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("tip", help="full commit ID in this trusted local repository")
    parser.add_argument("--merges", action="store_true", help="review first-parent changes of merges")
    args = parser.parse_args()
    source = Path.cwd()
    common, _ = repository(source)
    if (len(args.tip) not in (40, 64) or any(c not in "0123456789abcdef" for c in args.tip)
            or git(source, "cat-file", "-t", args.tip) != b"commit\n"):
        parser.error("expected a full local commit")
    flags = ["--first-parent", "--merges"] if args.merges else ["--no-merges"]
    sample = git(source, "rev-list", "--parents", "--min-parents=1", "-100", *flags, args.tip)
    rows = []
    objects = str(common / "objects")
    if any(c in objects for c in "\n\r"):
        parser.error("unsupported object store path")
    with tempfile.TemporaryDirectory(prefix="desk-test-") as root:
        repo = Path(root).resolve()
        fmt = "sha1" if len(args.tip) == 40 else "sha256"
        git(repo, "init", "--template=", "-b", "base", "--object-format=" + fmt)
        # Borrow the trusted source objects for this trial only. Only the
        # disposable clone's direct base ref changes between comparisons.
        (repo / ".git/objects/info").mkdir(exist_ok=True)
        (repo / ".git/objects/info/alternates").write_text(objects + "\n")
        for line in sample.decode("ascii").splitlines():
            candidate, base, *_ = line.split()
            ref = "refs/heads/base"
            git(repo, "update-ref", ref, base)
            options = SimpleNamespace(action="packet", reference=True, ref=ref, commit=candidate)
            try:
                raw = run(options, repo)
                options.action = "inspect-reference"
                options.expect_sha256 = hashlib.sha256(raw).hexdigest()
                result = run(options, repo)
                if result["base"] != base or result["commit"] != candidate:
                    raise RuntimeError("different revision")
                rows.append(dict(commit=candidate, status=result["status"], size=len(raw)))
            except ReviewError as error:
                rows.append(dict(commit=candidate, status=str(error)))
    available = sum(r["status"] == "available" for r in rows)
    print(json.dumps(dict(tip=args.tip, merges=args.merges, total=len(rows),
                          available=available, results=rows), indent=2))
    return 0 if rows and available == len(rows) else 1


if __name__ == "__main__":
    sys.exit(main())
