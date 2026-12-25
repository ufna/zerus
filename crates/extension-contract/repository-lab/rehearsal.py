"""Run an isolated end-to-end catalog rehearsal and print its measured outcomes."""

import json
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


def exercise(home: Path, mirror: Mirror) -> list[dict]:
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
             refuse: str | None = None, cut: str | None = None) -> None:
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
        outcomes.append({
            "case": case,
            "result": refuse or "verified",
            "lastAccepted": json.loads(history.read_bytes())["sequence"],
            "requests": len(mirror.requests),
            "targetRequested": downloaded,
        })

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
    step("two-root-changes", rotated, accept=third)
    if mirror.requests[:2] != [root2, root3]:
        raise AssertionError("Expected both intermediate trust transitions in order")
    cached = {p: d for p, d in rotated.items() if p not in (root2, root3)}
    step("restart", cached, accept=third)
    if root2 in mirror.requests or root3 in mirror.requests:
        raise AssertionError("Expected cached root history on restart")
    repo.rotate_root(endorsed=False)
    step("unendorsed-root", repo.publish(author.issue(tool, 43)), refuse="metadata")
    step("restored-mirror", cached, accept=third)
    return outcomes


def rehearse() -> list[dict]:
    with TemporaryDirectory(prefix="zerus-repository-") as directory, Mirror({}) as mirror:
        return exercise(Path(directory), mirror)


if __name__ == "__main__":
    print(json.dumps(rehearse(), indent=2))
