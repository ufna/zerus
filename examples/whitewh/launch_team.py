"""Prepare a new source operator. Only separate consent can enroll the team."""

from __future__ import annotations

from contextlib import suppress
from functools import wraps
import os
from pathlib import Path
import re
import stat
import sys
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import configure
    import control
    from control import Refused, require
finally:
    sys.path.pop(0)


def _private_errors(function):
    @wraps(function)
    def call(*args, **kwargs):
        try:
            return function(*args, **kwargs)
        except Refused:
            raise
        except Exception:
            # Owner responses, SQLite errors and OS paths are private.
            raise Refused("unavailable") from None
    return call


def _private(path):
    info = control.canonical(str(path)).lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid()
            and stat.S_IMODE(info.st_mode) == 0o700, "private_directory_required")
    return info


def _home(parent):
    require(sys.platform == "linux", "linux_required")
    info = _private(parent)
    root = parent / "operator"
    control.outside_checkout(root)
    require(control.KIT not in root.parents, "external_storage_required")
    require(len(os.fsencode(parent / "panel/views.sock")) < 108, "panel_path_too_long")
    return info


def _empty(parent):
    with os.scandir(parent) as entries:
        require(next(entries, None) is None, "empty_directory_required")


def _trusted_cli(cli):
    require(cli.name == "hgs" and control.KIT not in cli.parents, "invalid_cli")
    control.outside_checkout(cli)


def _local_paths(parent, folder, cli):
    for path in (folder, cli):
        control.canonical(str(path))
    require(folder.is_dir() and folder != parent and folder not in parent.parents
            and parent not in folder.parents and folder not in cli.parents, "unsafe_folder")
    _trusted_cli(cli)


def _paths(parent, folder, cli, program):
    _local_paths(parent, folder, cli)
    control.canonical(str(program))
    require(folder not in program.parents, "unsafe_folder")
    if program != control.BASE:
        control.private(program.parent)
        control.outside_checkout(program)
    code = control.read(program, control.MAX_SIZE, public=program == control.BASE)
    require(control.recognized(code), "wrong_program")
    pin = control.source_pin(code)
    require(pin is None or pin.startswith("plan/"), "fresh_team_required")
    return code


def _plan(source, findings, *, private=False, operations=configure.DEFAULT_OPERATIONS, prior_sha256=None):
    """Only parse JSON and render the trusted kit. A downloaded plan is never a module."""
    require(type(findings) is bool, "invalid_settings")
    try:
        control.canonical(str(source))
        raw = control.read(source, configure.PLAN_LIMIT, public=not private)
    except (OSError, Refused, ValueError):
        raise Refused("unreadable_plan") from None
    try:
        draft, code = configure.plan_bytes(raw, findings=findings, operations=operations, prior_sha256=prior_sha256)
    except (ValueError, RecursionError) as error:
        field = re.fullmatch(r"Invalid team plan field ([a-z0-9 .+]{1,32})", str(error))
        if field:
            raise Refused("invalid_plan_field " + field[1]) from None
        raise Refused("invalid_plan_json") from None
    message, result = control.session_host.Host.message_limits(code)
    draft.update(source=str(source), fileSha256=control.digest(raw), maxTextBytes=message, resultTextBytes=result)
    return draft, raw, code


@_private_errors
def preview_plan(source: Path, *, findings=False) -> dict:
    """Preview a new team without creating any files, invoking a CLI or contacting an owner."""
    return _plan(source, findings)[0]


def _empty_program(findings, operations, *, prior_sha256=None):
    return configure.render(configure.whitewh.TARGET_COUNT, findings=findings, operations=operations,
                            prior_sha256=prior_sha256)


def _owner(cli, count, text_bytes):
    """Use only the SDK's local read route. Skip every row of the approvals page."""
    require(os.environ.get("HGS_TRACKING") != "0", "tracking_required")
    before = cli.lstat()
    cli_sha = control.executable(str(cli))
    endpoint = control.session_host._OwnerCLI(cli)
    endpoint.cli_timeout = 10

    def query(args, body=None):
        current = control.canonical(str(cli)).lstat()
        require(os.path.samestat(before, current) and before.st_ctime_ns == current.st_ctime_ns, "changed_cli")
        return endpoint._query(None, None, ["extension", "provider", *args], body)

    description = query(["--describe"])
    api = description.get("sessionAuthority")
    require(isinstance(api, dict) and api.get("api") == "session.owner/1", "unsupported_owner")
    capacity = api.get("maxTargets", 8)
    operations = api.get("operations", ["start", "send", "action"])
    require(type(capacity) is int and capacity >= count
            and isinstance(operations, list) and all(op in operations for op in ("start", "send", "action"))
            and (not text_bytes or api.get("resultTextBytes") == text_bytes), "owner_settings_unsupported")
    # The access cursor is a signed 64-bit SQLite sequence number.
    page = control.encode(dict(after=2**63 - 1, limit=1))
    machine = query(["access", "--json"], page).get("owner")
    require(control.session_host._id(machine), "invalid_owner")
    return machine, cli_sha


def _settings(data, plan, plan_sha=None):
    # Additional settings are opt-in. An edited quick-setup config cannot silently
    # turn into an advanced or remote proposal on reopening.
    pins = dict(format="whitewh.setup/1", configSha256=control.digest(data), scopeSha256=plan["scopeSha256"])
    if plan_sha is not None:
        pins["planSha256"] = plan_sha
    return control.encode(pins)


def _advanced_paths(parent, scope):
    _trusted_cli(Path(scope["cli"]))
    require(parent not in Path(scope["cli"]).parents and parent not in Path(scope["program"]).parents,
            "external_storage_required")
    for target in scope["review"]["targets"]:
        # Remote pathnames belong to their owner. The SDK binds them at enrollment.
        if target.get("alias") is None:
            folder = Path(target["slots"][0]["folder"])
            require(parent not in folder.parents and parent != folder, "unsafe_folder")


def _save(parent, home, data, cli_sha, program_sha, *, mixed=False, imported=None, seed=None):
    """Create exclusively and roll back only our own entries on preparation failure."""
    require(len(data) <= control.LIMIT, "oversize_scope")
    directory = os.open(parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    created = []

    def save(name, value):
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with os.fdopen(os.open(name, flags, 0o600, dir_fd=directory), "wb") as file:
            created.append((name, os.fstat(file.fileno()), os.unlink))
            file.write(value)
            file.flush()
            os.fsync(file.fileno())

    try:
        require(os.path.samestat(home, os.fstat(directory)), "changed_directory")
        _empty(directory)
        os.mkdir("panel", mode=0o700, dir_fd=directory)
        created.append(("panel", os.stat("panel", dir_fd=directory, follow_symlinks=False), os.rmdir))
        save("config.json", data)
        if seed is not None:
            raw, code = seed
            if raw is not None:
                save("plan.json", raw)
            save("team.py", code)
            result = control.execute(_args(parent, "plan"))
            save("setup.json", _settings(data, result, control.digest(raw) if raw is not None else None))
            _check_setup(parent, result)
        elif mixed or imported is not None:
            result = control.execute(_args(parent, "plan"))
            require(imported is None or result == imported, "different_proposal")
            _advanced_paths(parent, result["scope"])
            save("setup.json", _settings(data, result))
        else:
            result = review(parent)
        os.fsync(directory)
        scope = result["scope"]
        require(scope["cliSha256"] == cli_sha and scope["review"]["sha256"] == program_sha
                and os.path.samestat(home, _home(parent))
                and control.read(parent / "config.json", control.LIMIT) == data, "different_proposal")
        return result
    except BaseException:
        for name, original, remove in reversed(created):
            with suppress(OSError):
                if os.path.samestat(original, os.stat(name, dir_fd=directory, follow_symlinks=False)):
                    remove(name, dir_fd=directory)
        raise
    finally:
        os.close(directory)


@_private_errors
def prepare(parent: Path, folder: Path, cli: Path, agent: str | tuple[str, ...], minutes: int, limit: int,
            *, program: Path | None = None, draft: dict | None = None, findings=False) -> dict:
    """Discover the selected local owner and save an unapproved, recoverable plan."""
    home = _home(parent)
    _empty(parent)
    mixed = isinstance(agent, tuple)
    choices = agent if mixed else (agent,)
    require(1 <= len(choices) <= 16 and all(value in ("codex", "claude") for value in choices), "invalid_agent")
    require(type(minutes) is int and 1 <= minutes <= 1440, "invalid_minutes")
    require(type(limit) is int and 1 <= limit <= control.MAX_OPERATIONS, "invalid_budget")
    operations = max(control.DEFAULT_OPERATIONS, limit)
    require(type(findings) is bool and (not findings or (program is None and draft is None)), "invalid_settings")
    seed = None
    if findings or (program is None and draft is None and limit > control.DEFAULT_OPERATIONS):
        _local_paths(parent, folder, cli)
        program, code = parent / "team.py", _empty_program(findings, operations)
        seed = None, code
    elif draft is None:
        program = control.BASE if program is None else program
        code = _paths(parent, folder, cli, program)
        require(control.operation_limit(code) == operations, "different_operation_limit")
    else:
        require(program is None, "one_source_required")
        _local_paths(parent, folder, cli)
        checked, raw, code = _plan(Path(draft["source"]), bool(draft["resultTextBytes"]))
        require(checked == draft, "changed_plan")
        require(checked["onePass"]["operations"] <= operations, "plan_over_budget")
        if operations > control.DEFAULT_OPERATIONS:
            # Only the operator's explicit choice can raise the limit. The
            # approval below covers the resulting program and owner grant.
            _, code = configure.plan_bytes(raw, findings=bool(draft["resultTextBytes"]), operations=operations)
        program = parent / "team.py"
        seed = raw, code
    count = int(re.search(rb'"targets":"([0-9]+)"', code[:256])[1])
    require(not mixed or len(choices) == count, "wrong_target_count")
    info = folder.stat()
    slots = [dict(agent=value, folder=str(folder), expected_directory=[info.st_dev, info.st_ino])
             for value in (choices if mixed else choices * count)]
    machine, cli_sha = _owner(cli, count, control.session_host.Host.message_limits(code)[1])
    config = dict(program=str(program), cli=str(cli), project=str(uuid.uuid4()),
                  expires=int(time.time()) + minutes * 60, limit=limit,
                  targets=[dict(machine=machine, slots=[slot]) for slot in slots])
    return _save(parent, home, control.encode(config), cli_sha, control.digest(code), mixed=mixed, seed=seed)


@_private_errors
def import_config(parent: Path, source: Path, cli: Path) -> dict:
    """Validate the original and a byte-for-byte private copy without running the CLI."""
    home = _home(parent)
    _empty(parent)
    control.canonical(str(source))
    control.private(source.parent)
    control.outside_checkout(source)
    control.canonical(str(cli))
    _trusted_cli(cli)
    data = control.read(source, control.LIMIT)
    _, plan = control.proposal(parent / "operator", str(source))
    scope = plan["scope"]
    require(scope["cli"] == str(cli), "different_cli")
    _advanced_paths(parent, scope)
    require(control.read(source, control.LIMIT) == data, "changed_file")
    return _save(parent, home, data, scope["cliSha256"], scope["review"]["sha256"], imported=plan)


def _args(parent, action, *options):
    args = [action, "--operator", str(parent / "operator")]
    if action in ("plan", "install"):
        args.extend(["--config", str(parent / "config.json")])
    return control.parse([*args, *options])


def _review(parent, *, state=None):
    _home(parent)
    _private(parent / "panel")
    generation = None
    root = parent / "operator"
    if state is not None or os.path.lexists(root):
        saved = status(parent)
        require(saved["status"] == (state or "enrolling"), "inactive" if state == "active" else "not_enrolling")
        generation = saved["generation"]
        _, result = control.proposal(root, str(parent / "config.json"))
        require(result["scopeSha256"] == saved["scopeSha256"], "different_proposal")
    else:
        result = control.execute(_args(parent, "plan"))
    _check_setup(parent, result)
    return result, generation


def _check_setup(parent, result):
    scope = result["scope"]
    settings = parent / "setup.json"
    generated = Path(scope["program"]) == parent / "team.py"
    if generated or os.path.lexists(settings):
        data = control.read(parent / "config.json", control.LIMIT)
        plan_sha = None
        operations = max(control.DEFAULT_OPERATIONS, scope["review"]["limit"])
        pin = scope["review"]["sha256"]
        findings = bool(scope.get("resultTextBytes"))
        if generated and os.path.lexists(parent / "plan.json"):
            draft, _, _ = _plan(parent / "plan.json", findings, private=True, operations=operations, prior_sha256=pin)
            require(not draft["overBudget"] and draft["sha256"] == pin, "different_proposal")
            plan_sha = draft["fileSha256"]
            # Keep task text local. Only the original program digest goes into the owner's approval.
            result["draft"] = draft
        elif generated:
            require(pin == control.digest(_empty_program(findings, operations, prior_sha256=pin)),
                    "different_proposal")
        require(control.read(settings, 512) == _settings(data, result, plan_sha), "different_proposal")
        if not generated:
            _advanced_paths(parent, scope)
            return
    targets = scope["review"]["targets"]
    target = targets[0]
    slot = target["slots"][0]

    # Generated plans allow mixed agents, still in one shared local folder with default settings.
    def matches(other):
        agent = other["slots"][0]["agent"] if generated else slot["agent"]
        return other == dict(machine=target["machine"], slots=[dict(slot, agent=agent)])

    require(all(matches(other) for other in targets)
            and set(slot) == {"agent", "folder", "expected_directory"}
            and "per_hour" not in scope["review"], "local_defaults_required")
    code = _paths(parent, Path(slot["folder"]), Path(scope["cli"]), Path(scope["program"]))
    require(control.digest(code) == scope["review"]["sha256"], "different_proposal")


@_private_errors
def review(parent: Path) -> dict:
    """Reopen an unfinished plan without executing the selected CLI."""
    return _review(parent)[0]


@_private_errors
def verify_active(parent: Path, generation: str) -> dict:
    """Recheck the active scope before opening an existing team's controls."""
    plan, saved = _review(parent, state="active")
    require(type(generation) is str and generation == saved, "wrong_generation")
    return plan


@_private_errors
def install(parent: Path, digest: str) -> dict:
    """Enroll only after consent to this exact plan. Never start or schedule work."""
    require(type(digest) is str and review(parent)["scopeSha256"] == digest, "different_proposal")
    return control.execute(_args(parent, "install", "--scope", digest))


@_private_errors
def status(parent: Path) -> dict:
    _home(parent)
    return control.execute(_args(parent, "status"))


@_private_errors
def enroll(parent: Path, generation: str | None = None) -> dict:
    """Explicitly recover interrupted enrollment with the operator's original key."""
    _, saved = _review(parent, state="enrolling")
    require(generation is None or generation == saved, "wrong_generation")
    return control.execute(_args(parent, "enroll"), generation=saved)
