"""Narrow, process-scoped urgent intake for one preapproved WhiteWh Free phase."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import re
import secrets
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    from import_fork import unique
    from source_archive import ReviewError, _require, _sha, canonical, channel, recognized, session_host, session_update
finally:
    sys.path.pop(0)


def policy(meta):
    return {key: meta.get(key) for key in ("default", "rounds", "roles", "pools", "default_role", "catalog")}


def identity(scope, request):
    _require(type(request) is str and re.fullmatch(r"[a-f0-9]{32}", request), "invalid_request")
    return _sha(canonical(["whitewh.intake/1", scope["generation"], request]))[:32]


def payload(scope):
    digest = _sha(json.dumps(scope["policy"], sort_keys=True, ensure_ascii=False,
                             separators=(",", ":")).encode())
    return f"urgent {scope['phase']} {scope['expires']} {digest} {scope['title']}"


def recover(host, review, request):
    """Consult only a previously admitted notification, even after key expiry."""
    scope = review["scope"]
    _require(review["scopeSha256"] == _sha(canonical(scope)), "changed_review")
    ident = identity(scope, request)
    value = payload(scope)
    with host._lock(seconds=1):
        if not host._has("notifications"):
            return {"status": "absent"}
        old = host.db.execute("SELECT * FROM notifications WHERE request=?", (ident,)).fetchone()
        if not old:
            return {"status": "absent"}
        _require(old["activation"] == scope["generation"] and old["digest"] == _sha(value.encode()),
                 "different_proposal")
        if old["status"] != "unknown":
            return {"status": old["status"]}
        _require(host.generation == old["activation"], "stale_generation")
    # The host journal keeps this row. An existing request reaches outcome
    # only, never the input callback, even when the previous worker died.
    return host.notify(ident, value)


def plan(host, title, limit, expires):
    _require(type(limit) is int and 1 <= limit <= 16 and type(expires) is int, "invalid_limits")
    _require(type(title) is str and title.isprintable() and title.strip() == title and 0 < len(title) <= 96 and
             not title.startswith("[") and len(title.encode()) <= 108, "invalid_title")
    with host._lock(seconds=1):
        active = host.active(host.generation)
        _require(active and not host.unsettled() and not session_update.pending(host), "inactive")
        row = host.db.execute("SELECT program,expires FROM installation").fetchone()
        _require(recognized(row["program"]) and active["digest"] == _sha(row["program"]), "wrong_provider")
        _require(time.time() < expires <= min(row["expires"], time.time() + 3600), "invalid_expiry")
        checkpoint = host.state_dir / "checkpoint"
        _require(checkpoint.resolve(strict=True) == checkpoint and
                 checkpoint.with_name("checkpoint.initialized").is_file(), "missing_plan")
        with closing(sqlite3.connect(checkpoint.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            db.execute("PRAGMA trusted_schema=OFF")
            db.execute("BEGIN")
            _require(db.execute("PRAGMA user_version").fetchone()[0] in (1, 2, 101, 102), "wrong_schema")
            m = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
            free = m["phases"][-1]
            _require(free.get("free") and not free.get("closed") and free["released"] and not m["paused"]
                     and not m["error"], "need_open_free_phase")
            _require(db.execute("SELECT count(*) FROM task").fetchone()[0] + limit <= 64, "task_limit")
        scope = dict(generation=host.generation, program=active["digest"], team=m["name"], phase=len(m["phases"]),
                     title=title, expires=expires, limit=limit, policy=policy(m))
        return dict(scope=scope, scopeSha256=_sha(canonical(scope)))


class Watch:
    """A fixed instruction and current process key. No sender-controlled task text."""

    def __init__(self, host, review):
        self.host = host
        self.scope = review["scope"]
        _require(review["scopeSha256"] == _sha(canonical(self.scope)) and
                 plan(host, self.scope["title"], self.scope["limit"], self.scope["expires"]) == review,
                 "different_proposal")
        self.allowed = set()
        self.until = time.monotonic() + (self.scope["expires"] - time.time())
        self.key = secrets.token_hex(32)
        # The guest receives no key or authority over intake. The host chooses
        # a stable, separate identity even when a caller reuses an existing ID.
        self.payload = payload(self.scope)

    def submit(self, item):
        if not (type(item) is dict and set(item) == {"key", "request"} and type(item["key"]) is str
                and re.fullmatch(r"[a-f0-9]{64}", item["key"]) and secrets.compare_digest(self.key, item["key"])
                and type(item["request"]) is str and re.fullmatch(r"[a-f0-9]{32}", item["request"])):
            return {"status": "refused"}
        if time.time() >= self.scope["expires"] or time.monotonic() >= self.until:
            return {"status": "expired"}
        ident = identity(self.scope, item["request"])
        if ident not in self.allowed and len(self.allowed) >= self.scope["limit"]:
            return {"status": "limit"}
        self.allowed.add(ident)
        try:
            return self.host.notify(ident, self.payload)
        except (RuntimeError, ValueError, OSError, sqlite3.Error, EOFError, channel.ProtocolError):
            return {"status": "unknown"}


def serve(watch, reader, writer):
    _require(not writer.isatty(), "use_private_pipe")
    print(json.dumps({"key": watch.key}), file=writer, flush=True)
    for _ in range(128):
        line = reader.readline(257)
        if not line or len(line) > 256 or not line.endswith(b"\n"):
            return
        try:
            item = json.loads(line.decode("ascii"), object_pairs_hook=unique)
        except (ValueError, RecursionError):
            item = None
        print(json.dumps(watch.submit(item)), file=writer, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("action", choices=("plan", "serve", "recover"))
    parser.add_argument("--operator", type=Path, required=True)
    parser.add_argument("--title")
    parser.add_argument("--limit", type=int)
    parser.add_argument("--expires", type=int, help="Unix seconds, up to one hour")
    parser.add_argument("--scope")
    parser.add_argument("--request", help="Recover one submitted request from the original plan on stdin")
    args = parser.parse_args()
    try:
        _require(args.operator == args.operator.resolve(strict=True), "noncanonical_operator")
        session_host._private(args.operator)
        session_host._private(args.operator / "operator.db")
        with closing(session_host.Host(args.operator, cli="/usr/bin/false")) as host:
            if args.action == "recover":
                raw = sys.stdin.buffer.read(32769)
                _require(len(raw) <= 32768, "oversize_review")
                result = recover(host, json.loads(raw, object_pairs_hook=unique), args.request)
                print(json.dumps(result))
                return int(result["status"] == "unknown")
            review = plan(host, args.title, args.limit, args.expires)
            if args.action == "plan":
                print(json.dumps(review, sort_keys=True))
            else:
                _require(args.scope == review["scopeSha256"], "different_proposal")
                serve(Watch(host, review), sys.stdin.buffer, sys.stdout)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError, channel.ProtocolError):
        print('{"error":"intake_unavailable"}', file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
