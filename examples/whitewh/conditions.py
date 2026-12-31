"""Watch one operator-approved external wait without giving probes to WhiteWh."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    from import_fork import unique
    from source_archive import (ReviewError, _require, _sha, canonical, channel, identity_of,
                                recognized, session_host, session_update, validate_ticket)
    from review_git import run_bounded
finally:
    sys.path.pop(0)


def _digest(value):
    return _sha(canonical(value))


def _positive(value):
    return type(value) is int and 0 < value < 2**63


def _policy(program, commit=None, build=None, repo=None, run=None):
    pinned = type(commit) is str and re.fullmatch("[a-f0-9]{40}", commit) and commit != "0" * 40
    if program.name == "gh":
        _require(build is None and pinned and _positive(run) and type(repo) is str
                 and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_.-]{1,100}", repo)
                 and repo.split("/")[1] not in (".", ".."), "invalid_ci")
    else:
        _require(program.name == "hgs-tray" and repo is None and run is None
                 and (build is None or _positive(build)) and (commit is None or pinned)
                 and (commit or build), "invalid_build")
    return dict(program=str(program), commit=commit, build=build, repo=repo, run=run)


def _installation(path):
    """Approve an install location for updates, but one exact gh executable."""
    _require(path.is_absolute() and str(path).isprintable() and len(os.fsencode(path)) <= 1024
             and path.resolve(strict=True) == path, "invalid_program")
    for folder in path.parents:
        info = folder.lstat()
        sticky = info.st_uid == 0 and info.st_mode & stat.S_ISVTX and folder != path.parent
        _require(stat.S_ISDIR(info.st_mode) and info.st_uid in (0, os.geteuid())
                 and (sticky or not info.st_mode & 0o022) and not os.path.lexists(folder / ".git"),
                 "unsafe_installation")
    with open(path, "rb", opener=lambda name, flags: os.open(name, flags | os.O_NONBLOCK | os.O_NOFOLLOW)) as f:
        info = os.fstat(f.fileno())
        _require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid in (0, os.geteuid())
                 and not info.st_mode & 0o6022 and os.access(path, os.X_OK)
                 and f.read(4) in (b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"), "unsafe_executable")
    pin = _digest([info.st_dev, info.st_ino, info.st_ctime_ns, info.st_size, info.st_mode])
    anchor = path.parent
    if path.parts[-3:] == ("Contents", "MacOS", "hgs-tray") and path.parents[2].suffix == ".app":
        anchor = path.parents[3]  # macOS installs a fresh bundle.
    approval = dict(directory=identity_of(anchor, anchor.stat()), owner=info.st_uid)
    if path.name == "gh":
        approval.update(executable=pin, home=_sha(os.fsencode(Path.home())))
    return approval, pin


def _review(host, task, until, target):
    _require(type(task) is int and 1 <= task <= 64, "invalid_task")
    policy = _policy(**dict(target, program=Path(target["program"])))
    program = Path(policy["program"])
    _require(not program.is_relative_to(host.root), "invalid_program")
    approval, pin = _installation(program)
    host._current()
    active = host.active(host.generation)
    _require(active and not host.unsettled() and not session_update.pending(host), "inactive_operator")
    install = host.control(limit=1)
    _require(install and install[0]["action"] == "install" and install[0]["package"] == "whitewh.teams",
             "wrong_installation")
    row = host.db.execute("SELECT program,expires FROM installation").fetchone()
    _require(active["digest"] == _sha(row["program"]) and recognized(row["program"]), "wrong_provider")
    _require(type(until) is int and time.time() < until <= min(row["expires"], time.time() + 7 * 86400),
             "invalid_deadline")
    path = host.state_dir / "checkpoint"
    _require(path.resolve(strict=True) == path and path.is_file()
             and path.with_name("checkpoint.initialized").is_file(), "missing_task")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        _require(db.execute("PRAGMA user_version").fetchone()[0] in (401, 402, 501, 502, 601, 602), "wrong_schema")
        row = db.execute("SELECT data FROM task WHERE number=?", (task,)).fetchone()
        _require(row, "missing_task")
        item = json.loads(row[0], object_pairs_hook=unique)
    park = item.get("park")
    _require(item["n"] == task and item["state"] == "parked" and type(park) is dict
             and set(park) == {"kind", "token", "note", "at"} and park["kind"] == "external"
             and type(park["note"]) is str and park["note"].isprintable() and 0 < len(park["note"].encode()) <= 60
             and _positive(park["at"]), "not_external")
    validate_ticket(park["token"])
    scope = dict(generation=host.generation, providerSha256=active["digest"], task=task,
                 taskSha256=_digest(item), label=park["note"], token=park["token"], parkedAt=park["at"],
                 until=until, target=policy, installation=approval, watcherSha256=_sha(Path(__file__).read_bytes()))
    return scope, pin


def plan(host, task, until, program, **condition):
    """A read-only proposal. The parked task contributes no command or query fields."""
    with host._lock(seconds=1):
        scope, _ = _review(host, task, until, _policy(program, **condition))
    return dict(scope=scope, scopeSha256=_digest(scope))


def _observe(target, timeout):
    program, repo = target["program"], target["repo"]
    env = {"LC_ALL": "C", "PATH": "/usr/bin:/bin"}
    if repo:
        env.update(HOME=str(Path.home()), GH_PROMPT_DISABLED="1", GH_NO_UPDATE_NOTIFIER="1",
                   GH_NO_EXTENSION_UPDATE_NOTIFIER="1")
        command = [program, "api", "--hostname", "github.com", "--method", "GET",
                   f"/repos/{repo}/actions/runs/{target['run']}"]
    else:
        command = [program, "--build-info"]
    try:
        raw = run_bounded("/", command, env, b"", 256 * 1024, timeout)
        data = json.loads(raw, object_pairs_hook=unique)
        if repo:
            if (type(data["id"]) is int and data["id"] == target["run"]
                    and data["repository"]["full_name"] == repo and data["head_sha"] == target["commit"]
                    and data["status"] == "completed"):
                if data["conclusion"] == "success":
                    return "met"
                if data["conclusion"] in ("failure", "cancelled", "timed_out", "startup_failure", "action_required"):
                    return "failed"
        elif (data["sourceDirty"] is False and re.fullmatch("[a-f0-9]{40}", data["sourceCommit"])
              and data["sourceCommit"] != "0" * 40
              and (not target["commit"] or data["sourceCommit"] == target["commit"])
              and (not target["build"] or "previewLabel" not in data and _positive(data["devBuildNumber"])
                   and data["devBuildNumber"] >= target["build"])):
            return "met"
    except (ReviewError, OSError, ValueError, RecursionError, KeyError, TypeError):
        pass  # A failed read, missing proof or unknown answer cannot decide a task.
    return None


def _delay(host, task, seconds):
    """Serialize polls under the operator lease, including restarts and competing watchers."""
    path = host.root / f"condition-{task}.clock"
    fd = os.open(path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        info = os.fstat(fd)
        _require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid() and info.st_nlink == 1
                 and not info.st_mode & 0o077 and info.st_size in (0, 1), "unsafe_clock")
        wait = info.st_mtime + seconds - time.time()
        if info.st_size and wait > 0:
            return wait
        _require(os.write(fd, b"1") == 1, "clock_unavailable")
        os.fsync(fd)
        if not info.st_size:
            directory = os.open(host.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
        return 0
    finally:
        os.close(fd)


def _approved(review, expected):
    scope = json.loads(canonical(review["scope"]))
    _require(_digest(scope) == expected == review["scopeSha256"], "changed_review")
    validate_ticket(scope["token"])
    return scope, _digest(["whitewh.condition/1", expected])[:32]


def _payload(scope, result):
    return f"condition {scope['token']} {scope['until']} {result}"


def _send(host, scope, ident, result):
    try:
        answer = host.notify(ident, _payload(scope, result))
    except (RuntimeError, ValueError, OSError, sqlite3.Error, EOFError, channel.ProtocolError):
        answer = {"status": "unknown"}
    return dict(answer, result=result)


def status(host, review, expected, *, recover=False):
    """Recovery can query a recorded admission, never originate one."""
    scope, ident = _approved(review, expected)
    with host._lock(seconds=1):
        row = host._has("notifications") and host.db.execute(
            "SELECT * FROM notifications WHERE request=?", (ident,)).fetchone()
        if not row:
            return {"status": "absent"}
        result = next((r for r in ("met", "failed") if _sha(_payload(scope, r).encode()) == row["digest"]), None)
        _require(result and row["activation"] == scope["generation"]
                 and row["status"] in ("applied", "unknown", "refused", "stale"), "changed_notification")
        if not recover or row["status"] != "unknown":
            return dict(status=row["status"], result=result)
        _require(host.generation == scope["generation"], "stale_generation")
    return _send(host, scope, ident, result)


def watch(host, review, expected, *, once=False):
    scope, ident = _approved(review, expected)
    target, task, until = scope["target"], scope["task"], scope["until"]
    end = time.monotonic() + (until - time.time())
    interval = 120 if target["repo"] else 60

    def remaining():
        return min(until - time.time(), end - time.monotonic())

    def check():
        current, pin = _review(host, task, until, target)
        _require(_digest(current) == expected, "changed_review")
        return pin

    while True:
        prior = status(host, review, expected)
        if prior["status"] != "absent":
            return prior
        if remaining() <= 0:
            return {"status": "expired"}
        with host._lock(seconds=1):
            before = check()
            delay = _delay(host, task, interval)
        left = remaining()
        if not delay and left > 0:
            answer = _observe(target, min(15, left))
            if answer and remaining() > 0:
                with host._lock(seconds=1):
                    _require(check() == before, "changed_program")
                if remaining() > 0:
                    return _send(host, scope, ident, answer)
            delay = interval
        if remaining() <= 0:
            return {"status": "expired"}
        if once:
            return {"status": "waiting"}
        time.sleep(max(0, min(delay, remaining())))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    verbs = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "watch", "status", "recover"):
        cmd = verbs.add_parser(name, allow_abbrev=False)
        cmd.add_argument("--operator", required=True, type=Path)
        if name == "plan":
            for key in ("task", "until"):
                cmd.add_argument("--" + key, required=True, type=int)
            cmd.add_argument("--program", required=True, type=Path)
            cmd.add_argument("--commit")
            cmd.add_argument("--build", type=int)
            cmd.add_argument("--repo")
            cmd.add_argument("--run", type=int)
        else:
            cmd.add_argument("--scope", required=True)
        if name == "watch":
            cmd.add_argument("--once", action="store_true")
    args = parser.parse_args(argv)
    try:
        _require(args.operator.resolve(strict=True) == args.operator, "invalid_operator")
        with closing(session_host.Host(args.operator, cli="/usr/bin/false")) as host:
            if args.action == "plan":
                result = plan(host, args.task, args.until, args.program, commit=args.commit,
                              build=args.build, repo=args.repo, run=args.run)
            else:
                raw = sys.stdin.buffer.read(8193)
                _require(len(raw) <= 8192, "oversize_review")
                review = json.loads(raw, object_pairs_hook=unique)
                if args.action == "watch":
                    result = watch(host, review, args.scope, once=args.once)
                else:
                    result = status(host, review, args.scope, recover=args.action == "recover")
        print(json.dumps(result, sort_keys=True))
        return int(args.action != "plan" and result != {"status": "applied", "result": "met"})
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError, OverflowError):
        print('{"error":"watch_unavailable"}', file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
