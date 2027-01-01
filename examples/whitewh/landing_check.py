"""One reviewed, offline exit-code decision before a WhiteWh local Land transaction."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import sys
import tempfile

import runner
import worker
from runner import _require, canonical, _digest, _sha, source, workspace


sandbox = runner.backend() if sys.platform in ("darwin", "linux") else None


def _policy(root, path):
    _require(sys.platform in ("linux", "darwin") and path.is_absolute() and path.resolve(strict=True) == path
             and not path.is_relative_to(root), "external_land_policy_required")
    parent = worker._folder(path.parent)
    info = worker._file(path, 16384)
    raw = runner._read(path, 16384, info)
    spec = json.loads(raw, object_pairs_hook=runner._unique)
    _require(type(spec) is dict and set(spec) == {"version", "argv", "seconds", "memoryMiB", "stdoutSha256", "exits"}
             and type(spec["version"]) is int and spec["version"] == 1
             and type(spec["seconds"]) is int and 1 <= spec["seconds"] <= 300
             and type(spec["memoryMiB"]) is int and 64 <= spec["memoryMiB"] <= 2048
             and runner._hex(spec["stdoutSha256"]) and spec["stdoutSha256"] != _sha(b""), "invalid_land_policy")
    argv = spec["argv"]
    _require(type(argv) is list and 3 <= len(argv) <= 16 and argv[:2] == ["/usr/bin/python3", "-ISB"]
             and all(type(a) is str and a.isprintable() and 1 <= len(a.encode()) <= 512 for a in argv)
             and re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_./-]*\.py", argv[2])
             and all(s.lower() not in ("", ".", "..", ".git") for s in argv[2].split("/")), "invalid_land_command")
    exits = spec["exits"]
    _require(type(exits) is dict and 1 <= len(exits) <= 16 and all(
        re.fullmatch(r"0|[1-9][0-9]{0,2}", code) and int(code) <= 125
        and decision in ("accepted", "returned", "held") for code, decision in exits.items()), "invalid_land_map")
    step = {key: spec[key] for key in ("argv", "seconds", "memoryMiB", "stdoutSha256")}
    platform = sandbox.toolchain([step])
    _require(not platform["missing"], "missing_land_tools")
    runtime = _digest([worker._runtime(), _sha(Path(__file__).read_bytes()),
                       _sha(Path(__file__).with_name("integration.py").read_bytes())])
    policy = dict(version=1, policySha256=_sha(raw), identity=_digest([parent, str(path), workspace._stamp(info)]),
                  argvSha256=_digest(argv), script=argv[2], exits=exits, seconds=step["seconds"],
                  memoryMiB=step["memoryMiB"], stdoutSha256=step["stdoutSha256"],
                  platformSha256=_digest(platform), runtimeSha256=runtime)
    return policy, step, platform


def review(root, repo, scope, path):
    proof = scope["build"]
    _require("landing" in proof, "no_landing_gate")
    return review_script(root, repo, proof, path)


def review_script(root, repo, proof, path):
    policy, _, _ = _policy(root, path)
    # This one path is literal, is part of the measured commit and cannot be a link.
    entry = source.git(repo, "--literal-pathspecs", "ls-tree", "-z", proof["head"], "--", policy["script"])
    _require(re.fullmatch(rb"100(?:644|755) blob [0-9a-f]{40,64}\t" + re.escape(policy["script"].encode()) + rb"\0",
                          entry), "missing_land_script")
    return policy


def prepare(root, repo, scope, path):
    return prepare_script(root, repo, scope["build"], path, scope["landCheck"])


@contextmanager
def prepare_script(root, repo, proof, path, expected):
    """Build a clean read-only tree outside the lock and check it against the original Build snapshot."""
    approved, step, platform = _policy(root, path)
    _require(approved == expected, "changed_land_policy")
    manifest, entries = source.manifest(repo, proof["head"], require_head=False)
    _require(all(manifest[k] == proof[k] for k in ("head", "tree", "repository")), "changed_land_source")
    workspace._paths(entries)
    with tempfile.TemporaryDirectory(prefix="whitewh-land-", dir=Path("/tmp").resolve(strict=True)) as scratch:
        archive, tree = Path(scratch) / "snapshot.tar", Path(scratch) / "source"
        tree.mkdir(mode=0o700)
        with archive.open("xb") as stream:
            os.fchmod(stream.fileno(), 0o600)
            digest = workspace._archive(repo, entries, {}, stream)["artifactSha256"]
        _require(digest == proof["snapshotSha256"], "changed_land_source")
        _, pins = worker._snapshot(archive, digest, tree)
        sandbox.execute(platform)

        def unchanged():
            _require(_policy(root, path)[0] == approved and all(runner._pin(p) == pin for p, pin in pins.items()),
                     "changed_land_inputs")

        def execute(deadline):
            unchanged()
            options = {"check": True} if sys.platform == "darwin" else {}
            event, output = sandbox.execute(platform, tree, step, deadline=deadline, **options)
            _require(not output, "unexpected_land_artifact")
            unchanged()
            return event

        yield execute


def decision(policy, event):
    """A missing exit, infrastructure failure or wrong output cannot release the task."""
    worker._event(event, False)
    if (event["state"] in ("passed", "failed") and 0 <= event["exit"] <= 125 and event["stdoutBytes"]
            and event["stdoutSha256"] == policy["stdoutSha256"] and not event["stderrBytes"]
            and event["stderrSha256"] == _sha(b"")):
        return policy["exits"].get(str(event["exit"]), "held")
    return "held"


def record(db, row, event):
    policy = row["scope"]["landCheck"]
    outcome = decision(policy, event)
    evidence = canonical(dict(approval=row["scopeSha256"], decision=outcome, step=event))
    db.execute("""CREATE TABLE IF NOT EXISTS whitewh_land_checks(
        ticket TEXT PRIMARY KEY, evidence BLOB NOT NULL, digest TEXT NOT NULL)""")
    ticket = row["scope"]["build"]["ticket"]
    db.execute("INSERT INTO whitewh_land_checks VALUES(?,?,?)", (ticket, evidence, _sha(evidence)))
    state = {"accepted": "queued", "returned": "cancelled", "held": "held"}[outcome]
    changed = db.execute("UPDATE whitewh_land SET state=? WHERE ticket=? AND state='checking'", (state, ticket))
    _require(changed.rowcount == 1, "changed_land_admission")


def verify(db, row):
    """Reconstruct the only allowed queue transition from a bounded measured exit."""
    state = row["status"]
    proof = row["scope"]["build"]
    stored = None
    if runner._exists(db, "whitewh_land_checks"):
        stored = db.execute("""SELECT CASE WHEN typeof(evidence)='blob' AND length(evidence) <= 2048
                               THEN evidence END,digest FROM whitewh_land_checks WHERE ticket=?""",
                            (proof["ticket"],)).fetchone()
    if "landCheck" not in row["scope"]:
        _require(not stored and state not in ("checking", "held"), "broken_queue")
        return row
    if not stored:
        _require(state in ("checking", "cancelled"), "missing_land_measurement")
        return dict(row, check=dict(decision="unknown"))
    data, digest = stored
    _require(data and _sha(data) == digest, "changed_land_measurement")
    check = json.loads(data, object_pairs_hook=runner._unique)
    outcome = decision(row["scope"]["landCheck"], check["step"])
    expected = dict(approval=row["scopeSha256"], decision=outcome, step=check["step"])
    _require(canonical(expected) == data and (state == "cancelled"
             or outcome == "accepted" and state in ("queued", "unknown", "confirmed")
             or outcome == "held" and state == "held"), "changed_land_measurement")
    return dict(row, check=check, checkEvidenceSha256=digest)
