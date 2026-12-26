"""Create or reproduce a data catalog with the same validators as Zerus."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent
CRATE = ROOT.parent / "crates/extension-contract"
HGS = None


def version(value):
    if not re.fullmatch(r"(?:0|[1-9][0-9]{0,9})(?:\.(?:0|[1-9][0-9]{0,9})){2}", value):
        raise ValueError(f"invalid version: {value}")
    parts = tuple(map(int, value.split(".")))
    if max(parts) >= 2**32:
        raise ValueError(f"out of range: {value}")
    return parts


def native(example, *args, data=b""):
    command = ([HGS, "extension", example] if HGS else
               ["cargo", "run", "--quiet", "--offline", "--locked", "--example", example, "--"])
    result = subprocess.run(
        [*command, *args], cwd=ROOT if HGS else CRATE, input=data, capture_output=True, timeout=180,
    )
    if result.returncode:
        raise ValueError(f"{example} {args[0]} failed: {result.stderr.decode().strip() or result.returncode}")
    return result.stdout


def manifest(folder, name):
    if not re.fullmatch(r"[a-z][a-z0-9-]*(?:\.[a-z][a-z0-9-]*)*-[0-9.]+\.json", name):
        raise ValueError(f"invalid manifest name: {name}")
    path = folder / "manifests" / name
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"missing regular file: {path}")
    return path


def sources(folder, records):
    result = []
    for row in records:
        prefix, _, package = row["id"].partition(".")
        if prefix != folder.name:
            raise ValueError("wrong namespace")
        result.append(manifest(folder, f'{package}-{row["version"]}.json'))
    return result


def build(folder, offers, withdrawals):
    args = [*offers]
    for path in withdrawals:
        args.extend(["--withdraw", path])
    return native("catalog", "build", folder.name, *args)


def review(folder, number, blob, history):
    # Only use names from a successfully parsed and digest-checked catalog.
    checked = json.loads(native("catalog", "check", "-", data=blob))
    active, retired = checked["packages"], checked["withdrawn"]
    offers, withdrawals = sources(folder, active), sources(folder, retired)
    if checked["namespace"] != folder.name or build(folder, offers, withdrawals) != blob:
        raise ValueError(f"{number}: catalog differs from source manifests")
    pins = {(r["id"], r["version"], r["digest"]) for r in retired}
    if not history["retired"].issubset(pins):
        raise ValueError(f"{number}: missing earlier withdrawal")
    history["retired"] = pins
    for row in retired:
        key = row["id"], row["version"]
        if history["digests"].setdefault(key, row["digest"]) != row["digest"]:
            raise ValueError(f"{number}: withdrawal digest changed for {key}")
    summaries = []
    for path, row in zip(offers, active):
        package, current = row["id"], version(row["version"])
        key = package, row["version"]
        if history["digests"].setdefault(key, row["digest"]) != row["digest"]:
            raise ValueError(f"{number}: changed contents at {key}")
        if current < history["latest"].get(package, current):
            raise ValueError(f"{number}: downgrade of {package}")
        if any(version(v) >= current for name, v, _ in pins if name == package):
            raise ValueError(f"{number}: withdrawn or older version of {package}")
        history["latest"][package] = current
        slots = json.loads(native("check", "--compatibility", path))
        # Never freeze today's maximum minor or the application version in the artifact.
        summaries.append({
            **row, "requires": {s["slot"]: s["required"] for s in slots},
            "permissions": json.loads(native("check", path))["permissions"],
        })
    metadata = {
        "schema": 1, "namespace": folder.name, "catalogVersion": number,
        "sha256": hashlib.sha256(blob).hexdigest(), "packages": summaries, "withdrawn": retired,
    }
    return (json.dumps(metadata, indent=2) + "\n").encode()


def check_folder(folder):
    if (folder.name == "review" or not re.fullmatch("[a-z][a-z0-9-]{0,39}", folder.name)
            or folder.is_symlink() or not folder.is_dir()):
        raise ValueError("choose a local namespace directory other than review")
    for child in (folder / "manifests", folder / "releases"):
        if child.is_symlink() or (child.exists() and not child.is_dir()):
            raise ValueError(f"expected a local directory: {child}")


def verify(folder):
    check_folder(folder)
    releases = folder / "releases"
    history = {"digests": {}, "latest": {}, "retired": set()}
    versions = sorted(releases.iterdir(), key=lambda p: version(p.name)) if releases.exists() else []
    for release in versions:
        if release.is_symlink() or not release.is_dir():
            raise ValueError(f"invalid release: {release}")
        listing, report = release / f"{folder.name}.json", release / "review.json"
        if (any(p.is_symlink() or not p.is_file() for p in (listing, report))
                or set(release.iterdir()) != {listing, report}):
            raise ValueError(f"unexpected release contents: {release}")
        if listing.stat().st_size > 256 * 1024 or report.stat().st_size > 256 * 1024:
            raise ValueError(f"oversized release: {release}")
        expected = review(folder, release.name, listing.read_bytes(), history)
        if expected != report.read_bytes():
            raise ValueError(f"{release.name}: inconsistent review metadata")
    return history, versions


def create(folder, number, offers, withdrawals):
    target = folder / "releases" / number
    requested = version(number)
    check_folder(folder)
    # This same-filesystem staging directory is also the single-writer lock.
    # An interrupted publication needs manual inspection before another run.
    stage = folder / ".publishing"
    stage.mkdir()
    listing, report = stage / f"{folder.name}.json", stage / "review.json"
    try:
        history, versions = verify(folder)
        if versions and requested <= version(versions[-1].name):
            raise ValueError("catalog version must advance")
        blob = build(folder, [manifest(folder, f) for f in offers], [manifest(folder, f) for f in withdrawals])
        metadata = review(folder, number, blob, history)
        target.parent.mkdir(exist_ok=True)
        listing.write_bytes(blob)
        report.write_bytes(metadata)
        stage.rename(target)
    except BaseException:
        listing.unlink(missing_ok=True)
        report.unlink(missing_ok=True)
        stage.rmdir()
        raise
    return target


def main():
    global HGS
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("namespace")
    parser.add_argument("--hgs", type=Path, help="absolute path to an installed hgs instead of Cargo")
    parser.add_argument("--new", metavar="X.Y.Z")
    parser.add_argument("--offer", action="append", default=[])
    parser.add_argument("--withdraw", action="append", default=[])
    args = parser.parse_args()
    if args.hgs and (not args.hgs.is_absolute() or not args.hgs.is_file()):
        parser.error("choose the absolute path to your installed hgs")
    HGS = args.hgs
    folder = ROOT / args.namespace
    if folder.parent != ROOT or folder.name != args.namespace:
        parser.error("choose a local namespace directory")
    try:
        if args.new:
            print(create(folder, args.new, args.offer, args.withdraw))
        elif args.offer or args.withdraw:
            parser.error("--offer and --withdraw require --new")
        else:
            _, versions = verify(folder)
            if not versions:
                parser.error("no releases to verify")
            print(f"{folder.name}: verified {len(versions)} releases through {versions[-1].name}")
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
