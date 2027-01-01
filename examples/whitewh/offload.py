"""Send a frozen, full build to a separately trusted WhiteWh worker and verify its answer."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import runner
    import worker
    from runner import workspace, source, _require, canonical, _digest, worker_request
finally:
    sys.path.pop(0)


def _controller():
    return _digest([source._sha(Path(p).read_bytes()) for p in (__file__, worker.__file__)])


def _live(host, until):
    deadline = host.db.execute("SELECT expires FROM installation").fetchone()[0]
    _require(type(until) is int and time.time() < until <= min(deadline, time.time() + 86400)
             and time.monotonic() < host._until, "invalid_expiry")


def plan(host, job, identity, until, folder, *, route=None, platform="linux", selection=None):
    """Pin one fresh transfer. No credentials, account names or workspace paths travel with it."""
    _require(runner._hex(identity) and job.full and not job.files and not job.assets
             and not job.base and not job.recheck and job.pool is None, "full_commit_required")
    _require(platform in ("linux", "macos"), "invalid_worker_platform")
    parent = worker._folder(folder)
    _require(not host.root.is_relative_to(folder) and not folder.is_relative_to(host.root)
             and not job.recipe.is_relative_to(folder) and not any(folder.iterdir()), "need_empty_transfer")
    _require(not runner._row(host.db, job.ticket) and not source._row(host.db, job.ticket), "already_reserved")
    proposal, gate, _, data, _ = runner._prepare(host, job, remote=True)
    _require(len({p for name, *_ in data[0] for p in Path(name).parents}) <= 4096, "source_limit")
    scope = proposal["scope"]
    _require(not scope["cacheSeconds"] and not scope["buildCacheSeconds"]
             and not scope["reuse"] and not scope["buildReuse"], "worker_cache_disabled")
    _live(host, until)
    scope["offload"] = dict(workerSha256=identity, platform=platform, expires=until, folderSha256=parent,
                           controllerSha256=_controller())
    if route is not None:
        scope["offload"]["route"] = route
    if selection is not None:
        _require(route is not None and runner._hex(selection), "invalid_worker_selection")
        scope["offload"]["selectionSha256"] = selection
    return dict(scope=scope, scopeSha256=_digest(scope)), gate, data


def _create(folder, name):
    return os.fdopen(os.open(name, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600, dir_fd=folder), "wb")


def issue(host, job, identity, until, folder, expected, *, route=None, platform="linux", selection=None):
    proposed, gate, (entries, _, steps, _) = plan(host, job, identity, until, folder, route=route,
                                                 platform=platform, selection=selection)
    _require(expected == proposed["scopeSha256"], "different_proposal")
    scope = proposed["scope"]
    fd = os.open(folder, workspace.DIRECTORY)
    try:
        _require(workspace.identity_of(folder, os.fstat(fd)) == scope["offload"]["folderSha256"],
                 "changed_transfer")
        def recheck():
            _require(worker._folder(folder) == scope["offload"]["folderSha256"]
                     and os.listdir(fd) == ["source.tar"]
                     and workspace._stamp((folder / "source.tar").lstat()) == stamp, "changed_transfer")
            _live(host, until)

        with _create(fd, "source.tar") as stream:
            snapshot = workspace._archive(job.repo, entries, {}, stream)
            stream.flush()
            os.fsync(stream.fileno())
            stamp = workspace._stamp(os.fstat(stream.fileno()))
        _require(snapshot["artifactSha256"] == scope["snapshotSha256"], "changed_snapshot")
        worker._snapshot(folder / "source.tar", scope["snapshotSha256"], None)
        runner._check_inputs(job, host.root, scope, steps, remote=True)
        recheck()
        key, _ = runner._reserve(host, scope, expected, gate)
        # Admission precedes publication of the request. An interrupted
        # handoff is never replenished by another build of this ticket.
        req = worker_request(scope, key)
        with host._lock(seconds=source.SETTLE_SECONDS), host.db as db:
            db.execute("BEGIN IMMEDIATE")
            _require(source.gate(host, job.ticket, measured=True) == gate, "changed_gate")
            row = runner._row(db, job.ticket)
            _require(row and row["request"] == key and row["approved"] == expected, "changed_reservation")
            runner._check_suite_state(db, scope)
            recheck()
            with _create(fd, "request.json") as stream:
                stream.write(canonical(req))
                stream.flush()
                os.fsync(stream.fileno())
            os.fsync(fd)
        return req
    finally:
        os.close(fd)


def _check_transfer(host, job, saved, fresh, steps):
    """Run inside the operator writer transaction at each admission."""
    scope = saved["scope"]
    target = scope["offload"]
    row = runner._read_result(host.db, job.ticket)
    _require(row == saved and row["status"] == "unconfirmed" and "receipt" not in row,
             "changed_reservation")
    gate = source.gate(host, job.ticket, measured=True)
    _require(dict(gate, **fresh, offload=target, reuse=None, buildReuse=None,
                  **({"suiteResets": scope["suiteResets"]} if "suiteResets" in scope else {})) == scope,
             "changed_gate")
    runner._check_suite_state(host.db, scope)
    runner._check_inputs(job, host.root, fresh, steps, remote=True)
    _live(host, target["expires"])


def settle(host, job, result, worker_scope, evidence):
    """Accept an independent operator witness only for a manually issued request."""
    return _settle(host, job, result, worker_scope, evidence, route=None)


def _settle(host, job, result, worker_scope, evidence, *, route):
    """Trust comes from the operator's worker channel, never from a digest inside a reply."""
    _require(runner._hex(worker_scope) and runner._hex(evidence) and job.full
             and not job.recheck and not job.base and not job.files and not job.assets and job.pool is None,
             "invalid_approval")
    saved = runner.status(host.root, job.ticket)
    _require("offload" in saved.get("scope", {}), "no_transfer")
    scope, key = saved["scope"], saved["request"]
    target = scope["offload"]
    _require(target.get("route") == route, "wrong_transfer_channel")
    measured = worker.verified(result, worker_request(scope, key), evidence, worker_scope_sha256=worker_scope)
    _require(measured["workerSha256"] == target["workerSha256"], "wrong_worker")
    binding = dict(workerScopeSha256=worker_scope, evidenceSha256=evidence,
                   platformSha256=measured["platformSha256"], resourceWaitMs=measured["resourceWaitMs"])
    if "platform" in target:
        _require(measured.get("platform") == target["platform"], "wrong_worker_platform")
        binding["platform"] = target["platform"]
    if "receipt" in saved:
        _require(saved["receipt"].get("offload") == binding, "different_receipt")
        return saved
    _require(target["controllerSha256"] == _controller(), "changed_controller")
    fresh, (_, _, steps, _) = runner._inputs(job, host.root, remote=True)
    _require(all(scope[k] == value for k, value in fresh.items()), "changed_inputs")
    record = {k: measured[k] for k in ("artifactSha256", "artifactBytes", "steps", "verdict", "measuredAt")}
    record.update(request=key, scopeSha256=saved["scopeSha256"], offload=binding)
    payload = f"{job.ticket} {record['verdict']} {_digest(record)}"
    with host._lock(seconds=source.SETTLE_SECONDS), host.db as db:
        db.execute("BEGIN IMMEDIATE")
        _check_transfer(host, job, saved, fresh, steps)
        db.execute("INSERT INTO whitewh_receipts VALUES(?,?,?)", (job.ticket, canonical(record), payload))
        runner._read_result(db, job.ticket)
        runner._remember_suites(db, scope, record)
    host.notify(key, payload)
    return runner.status(host.root, job.ticket)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    sub = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "issue", "settle"):
        cmd = sub.add_parser(name, allow_abbrev=False)
        for arg in ("operator", "recipe", "repo"):
            cmd.add_argument("--" + arg, required=True, type=Path)
        for arg in ("head", "ticket"):
            cmd.add_argument("--" + arg, required=True)
        if name == "settle":
            cmd.add_argument("--receipt", required=True, type=Path)
            cmd.add_argument("--worker-scope", required=True)
            cmd.add_argument("--evidence", required=True)
        else:
            cmd.add_argument("--worker", required=True)
            cmd.add_argument("--platform", choices=("linux", "macos"), default="linux")
            cmd.add_argument("--until", required=True, type=int)
            cmd.add_argument("--folder", required=True, type=Path)
            if name == "issue":
                cmd.add_argument("--scope", required=True)
    args = parser.parse_args()
    try:
        _require(args.operator.resolve(strict=True) == args.operator, "invalid_operator")
        job = runner.Job(args.ticket, args.repo, args.head, args.recipe, full=True)
        with closing(source.ToolHost(args.operator, cli="/usr/bin/false")) as host:
            if args.action == "settle":
                proof = worker._document(args.receipt, 32768)
                answer = settle(host, job, proof, args.worker_scope, args.evidence)
            else:
                params = host, job, args.worker, args.until, args.folder
                if args.action == "issue":
                    answer = issue(*params, args.scope, platform=args.platform)
                else:
                    answer = plan(*params, platform=args.platform)[0]
        print(json.dumps(answer, sort_keys=True))
        if args.action == "settle" and (answer["status"] != "applied" or answer["receipt"]["verdict"] != "pass"):
            raise SystemExit(1)
    except (runner.ReviewError, OSError, sqlite3.Error, ValueError, RuntimeError, KeyError, TypeError, RecursionError,
            OverflowError):
        print('{"error":"inspect_original_ticket"}', file=sys.stderr)
        raise SystemExit(2)


if __name__ == "__main__":
    main()
