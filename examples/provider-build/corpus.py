"""Verify complete changed bytes from fixed local history. Never check out a change."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "revision-desk"))
try:
    from review_git import ReviewError, git, packet, repository
finally:
    sys.path.pop(0)


# Each second pin covers the ordered IDs of ordinary commits with LF endings.
SAMPLES = {
    "providers": ("f7cf487ad5e7b23e94229e52692e355bea03b5aa",
                  "f8effc25da4c58a6bbe7aa7cd924ce76a63270af27f6f8b4a481ee8e689bce82"),
    "original": ("c1929f2287963f5c14fb02af838cd7aff972ca2a",
                 "2663835f007a0338b3f5ae335540ae2d5cb380207ee50589e988e9fed034fa1d"),
    "whitewh": ("cefaef467a2131980cadfed8ef52fb7985e4953a",
                "c1b97369a05d7a01e630d8fbcef8bfb44e4628b7edfd475c28bc2decd8bd4350"),
}
BASE = "refs/heads/base"


def _read_blobs(repo, ids):
    """Read each unique blob in this change, including binary data and deletions."""
    data = git(repo, "cat-file", "--batch", data=b"\n".join(ids) + b"\n",
               limit=128 << 20, timeout=30)
    pos = size = 0
    for oid in ids:
        end = data.find(b"\n", pos, pos + 128)
        fields = data[pos:end].split() if end > pos else []
        if len(fields) != 3 or fields[:2] != [oid, b"blob"] or not fields[2].isdigit():
            raise ReviewError("missing_blob")
        count = int(fields[2])
        pos = end + 1
        if data[pos + count:pos + count + 1] != b"\n":
            raise ReviewError("truncated_blob")
        object_id = hashlib.new("sha1" if len(oid) == 40 else "sha256", usedforsecurity=False)
        object_id.update(b"blob " + fields[2] + b"\0")
        object_id.update(memoryview(data)[pos:pos + count])
        if object_id.hexdigest().encode() != oid:
            raise ReviewError("wrong_blob")
        size += count
        pos += count + 1
    if pos != len(data):
        raise ReviewError("extra_data")
    return size, hashlib.sha256(data).digest()


def inspect(repo, candidate, expected_packet):
    """Check all objects in both snapshots and actually read the changed blobs."""
    def checked():
        raw = packet(repo, BASE, candidate, reference=True, preparing=True)
        if raw != expected_packet:
            raise ReviewError("different_reference")
        return json.loads(raw)

    doc = checked()
    changes = git(repo, "diff-tree", "-r", "--raw", "--no-abbrev", "--no-commit-id",
                  "--no-renames", "--no-textconv", "--no-ext-diff", "-z",
                  doc["base"], candidate, "--", limit=4 << 20)
    rows = changes.split(b"\0")
    if rows[-1] or len(rows) < 3 or len(rows) % 2 != 1:
        raise ReviewError("invalid_change")
    ids = set()
    for row in rows[:-1:2]:
        fields = row.split()
        if len(fields) != 5 or not row.startswith(b":"):
            raise ReviewError("invalid_change")
        for oid in fields[2:4]:
            if len(oid) != len(candidate) or any(c not in b"0123456789abcdef" for c in oid):
                raise ReviewError("invalid_change")
            if oid.strip(b"0"):
                ids.add(oid)
    size, blobs = _read_blobs(repo, sorted(ids))
    checked()
    return dict(status="verified", base=doc["base"], commit=candidate, tree=doc["tree"],
                paths=len(rows) // 2, blobs=len(ids), bytes=size,
                changeSha256=hashlib.sha256(hashlib.sha256(changes).digest() + blobs).hexdigest())


def measure(source, sample):
    tip, pin = SAMPLES[sample]
    common, _ = repository(source)
    pairs = git(source, "rev-list", "--parents", "--min-parents=1", "-100", "--no-merges",
                tip).decode("ascii").splitlines()
    ids = [row.split()[0] for row in pairs]
    if len(set(ids)) != 100 or hashlib.sha256(("\n".join(ids) + "\n").encode()).hexdigest() != pin:
        raise ReviewError("different_corpus")
    objects = os.fsencode(common / "objects")
    if b"\n" in objects or b"\r" in objects:
        raise ReviewError("unsupported_directory")
    results = []
    with tempfile.TemporaryDirectory(prefix="provider-history-") as folder:
        repo = Path(folder).resolve()
        git(repo, "init", "--template=", "-b", "base", "--object-format=sha1")
        info = repo / ".git/objects/info"
        info.mkdir(exist_ok=True)
        (info / "alternates").write_bytes(objects + b"\n")
        for pair in pairs:
            candidate, base = pair.split()
            git(repo, "update-ref", BASE, base)
            try:
                raw = packet(repo, BASE, candidate, reference=True, preparing=True)
                result = inspect(repo, candidate, raw)
                if result["base"] != base:
                    raise ReviewError("different_base")
                results.append(result)
            except ReviewError as error:
                results.append(dict(status=str(error), commit=candidate, base=base))
    return dict(tip=tip, idsSha256=pin, total=len(results), decisions=0, builds=0,
                verified=sum(r["status"] == "verified" for r in results), results=results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--sample", choices=SAMPLES, default="providers")
    report = measure(Path.cwd(), parser.parse_args().sample)
    print(json.dumps(report, indent=2))
    sys.exit(0 if report["verified"] >= 95 else 1)
