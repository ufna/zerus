"""Run an isolated end-to-end catalog rehearsal and print its measured outcomes."""

import json
import subprocess
import sys
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

from editions import MAX_EDITION_BYTES, Publisher, tool_path
from loopback import Mirror
from repository import Repository
from review import Refused, refresh


def target_path(files: dict[str, bytes]) -> str:
    (path,) = [p for p in files if p.startswith("/targets/")]
    return path


def native_review(home: Path, mirror: Mirror, bootstrap: bytes, publisher_key: str) -> dict:
    # A new process on every step forces the native client to reopen its own
    # private cache. Its only inputs are the original anchors and loopback port.
    command = tool_path().with_name("repository-review")
    mirror.requests.clear()
    result = subprocess.run(
        [command, home],
        input=json.dumps(mirror.connection(bootstrap, publisher_key)).encode(),
        capture_output=True, timeout=20, check=True,
    )
    row = json.loads(result.stdout)
    if not isinstance(row, dict) or set(row) != {"result", "lastAccepted"}:
        raise AssertionError("Unexpected native review format")
    return {
        **row,
        "targetRequested": any(path.startswith("/targets/") for path in mirror.requests),
        "requests": len(mirror.requests),
    }


def exercise(home: Path, mirror: Mirror, native: Path | None = None) -> list[dict]:
    repo = Repository()
    author = Publisher()
    other = Publisher()
    tool = tool_path()
    first = author.issue(tool, 40)
    second = author.issue(tool, 41)
    third = author.issue(tool, 42)
    history = home / "last.json"
    outcomes = []

    def step(case: str, files: dict[str, bytes], *, accept: bytes | None = None,
             refuse: str | None = None, cut: str | None = None) -> list[str]:
        before = history.read_bytes() if history.exists() else None
        mirror.files = files
        mirror.cut = cut
        mirror.requests.clear()
        # A new Updater reads only the original anchors and persisted state.
        try:
            reviewed = refresh(home, mirror.origin, repo.bootstrap, author.key)
        except Refused as exc:
            if str(exc) != refuse:
                raise AssertionError(f"{case}: unexpected refusal at {exc}") from exc
            if history.read_bytes() != before:
                raise AssertionError(f"{case}: failed refresh advanced the catalog")
        else:
            if reviewed != accept or refuse is not None:
                raise AssertionError(f"{case}: unexpected review")
            if json.loads(history.read_bytes()) != {
                "source": sha256(repo.bootstrap).hexdigest() + ":" + author.key,
                "sequence": json.loads(reviewed)["sequence"],
                "sha256": sha256(reviewed).hexdigest(),
            }:
                raise AssertionError(f"{case}: wrong edition checkpoint")
        downloaded = any(path.startswith("/targets/") for path in mirror.requests)
        if downloaded != (refuse in (None, "download", "publisher")):
            raise AssertionError(f"{case}: unexpected target access")
        row = {
            "case": case,
            "result": refuse or "verified",
            "lastAccepted": json.loads(history.read_bytes())["sequence"],
            "requests": len(mirror.requests),
            "targetRequested": downloaded,
        }
        requests = mirror.requests.copy()
        if native is not None:
            peer = native_review(native, mirror, repo.bootstrap, author.key)
            for field in ("result", "lastAccepted", "targetRequested"):
                if peer[field] != row[field]:
                    raise AssertionError(
                        f"{case}: {field} differed (Python {row[field]}, Rust {peer[field]})"
                    )
            row["native"] = peer
        outcomes.append(row)
        return requests

    original = repo.publish(first)
    step("initial", original, accept=first)
    step("unchanged", original, accept=first)
    step("missing-timestamp", {}, refuse="metadata")
    step("expired-timestamp", repo.publish(second, expired=True), refuse="metadata")
    release = repo.publish(second)
    snapshot = next(p for p in release if p.endswith(".snapshot.json"))
    step("wrong-snapshot", {**release, snapshot: b"{}"}, refuse="metadata")
    path = target_path(release)
    step("interrupted", release, refuse="download", cut=path)
    step("wrong-digest", {**release, path: b"!" + second[1:]}, refuse="download")
    step("retry", release, accept=second)
    step("metadata-rollback", original, refuse="metadata")
    step("edition-rollback", repo.publish(first), refuse="publisher")
    step("same-number-different-bytes", repo.publish(second + b" "), refuse="publisher")
    step("expired-edition", repo.publish(author.issue(tool, 42, expired=True)), refuse="publisher")
    step("wrong-author", repo.publish(other.issue(tool, 42)), refuse="publisher")
    step("wrong-namespace", repo.publish(author.issue(tool, 42, namespace="demo")), refuse="publisher")
    step("unapproved-handover", repo.publish(author.issue(tool, 42, successor=other)), refuse="publisher")
    step("oversized", repo.publish(b"x" * (MAX_EDITION_BYTES + 1)), refuse="limits")
    step("revoked", repo.publish(third, revoke=True), refuse="delegation")
    step("pre-revocation-replay", release, refuse="metadata")
    repo.rotate_root()
    repo.rotate_root()
    rotated = repo.publish(third)
    root2, root3 = "/metadata/2.root.json", "/metadata/3.root.json"
    step("missing-intermediate", {p: d for p, d in rotated.items() if p != root2}, refuse="metadata")
    rotation = step("two-root-changes", rotated, accept=third)
    if rotation[:2] != [root2, root3]:
        raise AssertionError("Expected both intermediate trust transitions in order")
    cached = {p: d for p, d in rotated.items() if p not in (root2, root3)}
    restart = step("restart", cached, accept=third)
    if root2 in restart or root3 in restart:
        raise AssertionError("Expected cached root history on restart")
    repo.rotate_root(endorsed=False)
    step("unendorsed-root", repo.publish(author.issue(tool, 43)), refuse="metadata")
    step("restored-mirror", cached, accept=third)
    return outcomes


def rehearse(*, compare: bool = False) -> list[dict]:
    with TemporaryDirectory(prefix="zerus-repository-") as directory, Mirror({}) as mirror:
        home = Path(directory) / "python"
        home.mkdir(mode=0o700)
        native = None
        if compare:
            native = Path(directory) / "rust"
            native.mkdir(mode=0o700)
        return exercise(home, mirror, native)


if __name__ == "__main__":
    if sys.argv[1:] not in ([], ["compare"]):
        raise SystemExit("usage: rehearsal.py [compare]")
    print(json.dumps(rehearse(compare=bool(sys.argv[1:])), indent=2))
