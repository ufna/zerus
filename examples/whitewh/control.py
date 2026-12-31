"""Review and drive a private WhiteWh source installation on Linux."""

import argparse
from contextlib import closing
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import time

KIT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(KIT / "examples/whitewh"), str(KIT)]
try:
    from configure import BASE, MAX_SIZE, recognized
    from import_fork import unique
    from source_archive import exportable
    from scripts.extensions.provider_lab import session_host, session_update, session_views
finally:
    del sys.path[:2]

PAGE = dict(provider="whitewh.teams", surface="page", selection=None)
LIMIT = 128 * 1024


class Refused(Exception):
    """Only fixed, local error codes may reach the console."""


def require(condition, code):
    if not condition:
        raise Refused(code)


def digest(value):
    return hashlib.sha256(value).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def canonical(value, *, new=False):
    path = Path(value)
    require(path.is_absolute() and str(path) == value and value.isprintable()
            and path.resolve(strict=not new) == path, "noncanonical_path")
    if new:
        require(not os.path.lexists(path), "occupied_path")
    return path


def private(path):
    session_host._private(path)
    require(path.is_dir(), "private_directory_required")


def outside_checkout(path):
    require(not any(p.name == ".git" or os.path.lexists(p / ".git") for p in path.parents),
            "external_storage_required")


def read(path, limit, *, public=False):
    with open(path, "rb", opener=lambda p, f: os.open(p, f | os.O_NOFOLLOW | os.O_NONBLOCK)) as src:
        info = os.fstat(src.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= limit
                and (public or (info.st_uid == os.geteuid() and not info.st_mode & 0o077)),
                "invalid_private_file")
        data = src.read(limit + 1)
        end = path.lstat()
        require(len(data) == info.st_size and os.path.samestat(end, info)
                and end.st_ctime_ns == info.st_ctime_ns, "changed_file")
        return data


def executable(value):
    path = canonical(value)
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_uid in (0, os.geteuid())
            and not info.st_mode & 0o022 and os.access(path, os.X_OK)
            and 0 < info.st_size <= 512 << 20, "invalid_cli")
    with path.open("rb") as stream:
        hasher = hashlib.sha256()
        for _ in range((info.st_size + 1048575) // 1048576):
            hasher.update(stream.read(1048576))
        end = path.lstat()
        require(stream.tell() == info.st_size and os.path.samestat(end, info)
                and end.st_ctime_ns == info.st_ctime_ns, "changed_cli")
        return hasher.hexdigest()


def proposal(root, config):
    """No executable candidate, project code or owner is invoked during review."""
    path = canonical(config)
    private(path.parent)
    outside_checkout(path)
    outside_checkout(root)
    data = json.loads(read(path, LIMIT).decode("utf-8"), object_pairs_hook=unique)
    program = canonical(data.pop("program"))
    if program != BASE:
        private(program.parent)
        outside_checkout(program)
    cli = data.pop("cli")
    require(set(data) - {"per_hour"} == {"project", "limit", "expires", "targets"}, "invalid_config")
    code = read(program, MAX_SIZE, public=program == BASE)
    require(recognized(code), "wrong_program")
    review = dict(data, package=PAGE["provider"], sha256=digest(code))
    session_host._scope(review)
    require(review["limit"] <= 128 and review.get("per_hour", 1) <= review["limit"], "invalid_budget")
    require(len(data["targets"]) == int(re.search(rb'"targets":"([0-9]+)"', code[:256])[1]),
            "wrong_target_count")
    routes = {}
    for entry in data["targets"]:
        require(len(entry["slots"]) == 1, "one_slot_per_target")
        alias = entry.get("alias")
        require(routes.setdefault(alias, entry["machine"]) == entry["machine"], "ambiguous_route")
        slot = entry["slots"][0]
        if alias is None:
            folder = canonical(slot["folder"])
            require(folder.is_dir() and folder not in root.parents and folder not in path.parents
                    and folder not in Path(cli).parents and folder not in program.parents,
                    "unsafe_folder")
            info = folder.stat()
            pin = [info.st_dev, info.st_ino]
            require(slot.setdefault("expected_directory", pin) == pin, "changed_folder")
    scope = dict(operator=str(root), program=str(program), cli=cli, cliSha256=executable(cli),
                 review=review)
    # Bind each complete origin, without displaying the native fingerprint.
    public = deepcopy(scope)
    for target in public["review"]["targets"]:
        origin = target["slots"][0].get("existing")
        if origin:
            origin["originSha256"] = digest(encode(origin))
            del origin["fingerprint"]
    require(len(encode(public)) <= LIMIT - 128, "oversize_scope")
    return scope, dict(scope=public, scopeSha256=digest(encode(public)))


def binding(host, cli, cli_sha, scope_sha):
    """Bind the saved routes and immutable approvals before contacting any owner."""
    row = host.db.execute("SELECT targets,digest,expires FROM installation").fetchone()
    owners = host.db.execute("SELECT machine,alias,approval FROM owners ORDER BY machine LIMIT 9")
    return digest(encode([str(host.root), host.generation, cli, cli_sha, scope_sha, digest(row[0]), row[1], row[2],
                          [(m, a, digest(data)) for m, a, data in owners]]))


def install(root, scope, fingerprint):
    with closing(session_host.Host.prepare(root, scope["program"], scope["review"], cli=scope["cli"])) as host:
        with host.db:
            host.db.execute("""CREATE TABLE whitewh_control(
                generation TEXT PRIMARY KEY, cli TEXT, cli_sha TEXT, binding TEXT, scope_sha TEXT)""")
            pin = binding(host, host.cli, scope["cliSha256"], fingerprint)
            host.db.execute("INSERT INTO whitewh_control VALUES(?,?,?,?,?)",
                            (host.generation, host.cli, scope["cliSha256"], pin, fingerprint))
        host.enroll()
        return status(host)


def status(host):
    host.active(host.generation)
    row = host.db.execute("SELECT state,budget,expires FROM installation").fetchone()
    return dict(status=row[0], generation=host.generation, remaining=row[1], expires=row[2],
                unresolved=host.unsettled())


def reference(token):
    return digest(token.encode("ascii"))


def save_build(host, value, ticket):
    path = canonical(value, new=True)
    require(path.parent == host.root.parent and ticket, "need_private_build_gate")
    outside_checkout(path)
    with host._lock(seconds=1):
        exportable(host, ticket)
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with os.fdopen(os.open(path, flags, 0o600), "wb") as file:
            file.write(ticket.encode("ascii") + b"\n")
            file.flush()
            os.fsync(file.fileno())


def display(host, args):
    request = session_views.SessionViews([host]).request
    if args.action == "view":
        frame = request(dict(PAGE, op="view"))
        view = frame["view"]
        ticket = None
        for row in view["rows"]:
            if row["label"] == "Build ticket":
                ticket, row["value"] = row["value"], "[private]"
        if args.build_file is not None:
            save_build(host, args.build_file, ticket)
        result = dict(offer=reference(frame["token"]), view=view)
        if "unresolved" in frame:
            result["unresolved"] = reference(frame["unresolved"]["token"])
        return result

    # The SDK retains at most 64 offers, 256 settled receipts and one pending
    # command. Resolve the original one-use token without exposing it.
    require(re.fullmatch("[0-9a-f]{64}", args.offer), "invalid_offer")
    require(host._has("view_tickets"), "unknown_offer")
    # Release the SQLite read lock before SessionViews commits on another connection.
    rows = host.db.execute("""SELECT token FROM view_tickets WHERE activation=?
                              AND surface='page' AND selection IS NULL LIMIT 321""", (host.generation,)).fetchall()
    token = next((row[0] for row in rows if reference(row[0]) == args.offer), None)
    if token is None:
        return {"status": "unknown" if args.action == "outcome" else "stale"}
    if args.action == "outcome":
        return request(dict(PAGE, op="outcome", token=token))
    event = dict(PAGE, op="command", token=token, id="pause" if args.action == "quiesce" else args.id)
    if args.action == "command" and args.value is not None:
        event["value"] = args.value
    return request(event)


def run(host, steps):
    require(1 <= steps <= 128, "invalid_steps")
    for n in range(steps):
        if n:
            time.sleep(1)
        require(not host.unsettled() and not session_update.pending(host), "unresolved_input")
        host.pump(read_timeout=30, read_budget=120)
        report = host.step()
        if report["idle"] or report["status"] in ("build", "waiting", "blocked"):
            break
    fields = ("status", "completed", "total", "held", "returns", "effects", "pending",
              "idle", "gate", "build_task", "build_attempt")
    return dict({k: report[k] for k in fields if k in report}, steps=n + 1)


def audit(host, args):
    if args.decisions:
        rows = host.control(args.after, args.limit)
        fields = ("seq", "stamp", "action", "outcome", "generation")
    else:
        rows = host.audit(args.after, args.limit)
        fields = ("seq", "stamp", "id", "op", "request", "state", "result", "problem", "delivery")
    return dict(rows=[{k: row[k] for k in fields} for row in rows],
                after=rows[-1]["seq"] if rows else args.after)


def execute(args):
    require(sys.platform == "linux", "linux_required")
    action = args.action
    root = canonical(args.operator, new=action in ("plan", "install"))
    private(root.parent)
    if action in ("plan", "install"):
        scope, review = proposal(root, args.config)
        if action == "plan":
            return review
        require(args.scope == review["scopeSha256"], "different_proposal")
        return install(root, scope, args.scope)

    private(root)
    # Refuse unrelated stores before Host can perform any SDK migration.
    database = root / "operator.db"
    session_host._private(database)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        require(db.execute("SELECT 1 FROM sqlite_schema WHERE name='whitewh_control' AND type='table'").fetchone(),
                "unrecognized_operator")
    with closing(session_host.Host(root, cli="/usr/bin/false")) as host:
        saved = host.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (host.generation,)).fetchone()
        require(saved, "unrecognized_operator")
        if action == "status":
            return dict(status(host), scopeSha256=saved["scope_sha"])
        if action == "audit":
            return audit(host, args)
        if action == "remove":
            require(host._status() == "revoked", "revoke_first")
            require(not host.unsettled() or args.acknowledge_unresolved, "unresolved_input")
            host.remove()
            return status(host)
        require(host._status() != "removed"
                and saved["binding"] == binding(host, saved["cli"], saved["cli_sha"], saved["scope_sha"]),
                "changed_installation")
        if action in ("enroll", "run", "revoke"):
            approved = saved["cli_sha"]
            if action == "revoke" and args.new_cli_sha256 is not None:
                # This invocation can only close the saved grant. Never change
                # the approved executable for enrollment or future dispatch.
                approved = args.new_cli_sha256
            require(approved == executable(saved["cli"]), "changed_cli")
            host.cli = saved["cli"]
        if action == "revoke":
            host.revoke()
            return status(host)
        row = host.db.execute("SELECT program,digest,expires FROM installation").fetchone()
        require(recognized(row[0]) and digest(row[0]) == row[1] and row[2] > time.time(), "inactive")
        if action == "enroll":
            host.enroll()
            return status(host)
        if action == "run":
            return run(host, args.steps)
        return display(host, args)


class Parser(argparse.ArgumentParser):
    def error(self, message):
        raise Refused("invalid_arguments")


def parse(argv):
    parser = Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "install", "enroll", "status", "view", "command", "quiesce", "outcome",
                 "run", "audit", "revoke", "remove"):
        sub = actions.add_parser(name, allow_abbrev=False)
        sub.add_argument("--operator", required=True)
        if name in ("plan", "install"):
            sub.add_argument("--config", required=True)
        if name == "install":
            sub.add_argument("--scope", required=True)
        if name == "view":
            sub.add_argument("--build-file")
        if name in ("command", "outcome", "quiesce"):
            sub.add_argument("--offer", required=True)
        if name == "command":
            sub.add_argument("--id", required=True)
            sub.add_argument("--value")
        if name == "run":
            sub.add_argument("--steps", type=int, default=1)
        if name == "revoke":
            sub.add_argument("--new-cli-sha256")
        if name == "remove":
            sub.add_argument("--acknowledge-unresolved", action="store_true")
        if name == "audit":
            sub.add_argument("--after", type=int, default=0)
            sub.add_argument("--limit", type=int, default=20)
            sub.add_argument("--decisions", action="store_true")
    return parser.parse_args(argv)


def main(argv=None):
    try:
        result = execute(parse(argv))
        data = encode(result)
        require(len(data) <= LIMIT, "oversize_output")
        print(data.decode("ascii"))
        return 0
    except Exception as error:
        # Owner, argparse, file and guest exceptions can contain private text.
        code = str(error) if isinstance(error, Refused) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
