"""Review, measure and attest a single WhiteWh build gate from the trusted operator."""

import argparse
from contextlib import ExitStack, closing, contextmanager, suppress
from dataclasses import dataclass
from itertools import islice
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import stat
import sys
import tempfile
import time

if __name__ == "__main__" and sys.platform != "linux":
    print('{"error":"unsupported_host"}', file=sys.stderr)
    raise SystemExit(2)

if sys.platform in ("linux", "darwin"):
    import fcntl

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import assets
    import compile_units
    import runner_sandbox as sandbox
    import source_archive as source
    import workspace
    from source_archive import ReviewError, _read, _require, _sha, canonical, git, validate_ticket
    if sys.platform == "darwin":
        import runner_macos
finally:
    sys.path.pop(0)


BUILD_CACHE_SLOTS = 4
MAX_PARTICIPANTS = 64
POOL_ENTRY = re.compile(r"(wait|run)-([0-9]{20})-([0-9a-f]{32})-([0-9]{2})-([0-9a-f]{64})")


@dataclass(frozen=True)
class Job:
    ticket: str
    repo: Path
    head: str
    recipe: Path
    files: tuple = ()
    base: str = None
    full: bool = False
    fresh: bool = False
    pool: Path = None
    slots: int = 1
    wait: int = 0
    recheck: bool = False
    assets: Path = None
    quarantine_days: int = None


def _digest(value):
    return _sha(canonical(value))


def backend():
    """Use the same pinned system executor for installed tools and standalone workers."""
    _require(sys.platform in ("linux", "darwin"), "unsupported_host")
    return runner_macos if sys.platform == "darwin" else sandbox


def pool_info(pool, *, count=1, wait=0):
    """Review a private local pool without joining or writing anything."""
    _require(sys.platform in ("linux", "darwin"), "unsupported_host")
    _require(isinstance(pool, Path) and pool.is_absolute() and pool.resolve(strict=True) == pool
             and not any(workspace._exists(p / ".git") for p in (pool, *pool.parents)), "invalid_pool")
    config = pool / "capacity"
    folder, pin = pool.lstat(), config.lstat()
    _require(stat.S_ISDIR(folder.st_mode) and stat.S_ISREG(pin.st_mode)
             and all(i.st_uid == os.geteuid() and not i.st_mode & 0o077 for i in (folder, pin)), "invalid_pool")
    raw = _read(config, 3, pin)
    _require(re.fullmatch(rb"[1-9][0-9]?\n", raw) and 1 <= int(raw) <= 32
             and type(count) is int and 1 <= count <= int(raw)
             and type(wait) is int and 0 <= wait <= 300, "invalid_resources")
    identity = _digest([workspace.identity_of(pool, folder), workspace._stamp(pin), int(raw)])
    return dict(identity=identity, capacity=int(raw), count=count, wait=wait)


@contextmanager
def _try_lock(fd):
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        yield False
        return
    try:
        yield True
    finally:
        fcntl.flock(fd, fcntl.LOCK_UN)


def _participants(directory, info, *, reap=True):
    """The directory lock serializes registration, admission and dead-marker recovery."""
    active, used, waiting = 0, 0, []
    with os.scandir(directory) as entries:
        names = [entry.name for entry in islice(entries, MAX_PARTICIPANTS + 2)]
    # Finish the bounded scan before removing abandoned entries.
    _require(len(names) <= MAX_PARTICIPANTS + 1, "resource_queue_full")
    for name in names:
        if name == "capacity":
            continue
        match = POOL_ENTRY.fullmatch(name)
        pin = os.stat(name, dir_fd=directory, follow_symlinks=False)
        _require(match and pin.st_uid == os.geteuid() and stat.S_ISREG(pin.st_mode)
                 and not pin.st_mode & 0o077 and pin.st_nlink == 1 and not pin.st_size, "invalid_pool_entry")
        fd = os.open(name, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=directory)
        try:
            _require(os.path.samestat(pin, os.fstat(fd)), "changed_pool")
            with _try_lock(fd) as abandoned:
                if abandoned:
                    if reap:
                        os.unlink(name, dir_fd=directory)
                    continue
        finally:
            os.close(fd)
        state, _, _, units, identity = match.groups()
        _require(identity == info["identity"] and 1 <= int(units) <= info["capacity"], "changed_pool")
        if state == "run":
            active += 1
            used += int(units)
        else:
            waiting.append(name)
    return active, used, sorted(waiting)


def available_slots(pool, info):
    """A read-only hint for remote selection. A waiter always has priority over a new job."""
    directory = os.open(pool, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        with _try_lock(directory) as turn:
            if not turn:
                return 0
            _require(os.path.samestat(pool.lstat(), os.fstat(directory))
                     and pool_info(pool, count=info["count"], wait=info["wait"]) == info, "changed_pool")
            active, used, waiting = _participants(directory, info, reap=False)
            _require(used <= info["capacity"], "changed_pool")
            return 0 if waiting or active >= MAX_PARTICIPANTS else info["capacity"] - used
    finally:
        os.close(directory)


@contextmanager
def slots(pool, *, count=1, wait=0):
    """Claim one FIFO turn and all requested slots, without any operator lock."""
    info = pool_info(pool, count=count, wait=wait)
    started = time.monotonic()
    directory = os.open(pool, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    owner = None
    try:
        while True:
            with _try_lock(directory) as turn:
                if turn:
                    _require(os.path.samestat(pool.lstat(), os.fstat(directory))
                             and pool_info(pool, count=count, wait=wait) == info, "changed_pool")
                    active, used, waiting = _participants(directory, info)
                    if owner is None:
                        _require(active + len(waiting) < MAX_PARTICIPANTS, "resource_queue_full")
                        order = 1 + (int(waiting[-1].split("-")[1]) if waiting else 0)
                        name = (f"wait-{order:020d}-{secrets.token_hex(16)}-"
                                f"{count:02d}-{info['identity']}")
                        owner = os.open(name, os.O_CREAT | os.O_EXCL | os.O_RDWR | os.O_NOFOLLOW,
                                        0o600, dir_fd=directory)
                        fcntl.flock(owner, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        waiting.append(name)
                    _require(name in waiting and os.path.samestat(os.fstat(owner),
                             os.stat(name, dir_fd=directory, follow_symlinks=False)), "changed_pool")
                    if waiting[0] == name and used + count <= info["capacity"]:
                        running = "run-" + name[5:]
                        _require(not workspace._exists(running, directory), "changed_pool")
                        os.rename(name, running, src_dir_fd=directory, dst_dir_fd=directory)
                        name = running
                        break
            remaining = started + wait - time.monotonic()
            _require(remaining > 0, "resource_busy")
            time.sleep(min(0.05, remaining))
            _require(time.monotonic() < started + wait, "resource_busy")
        # Only the marker lock is held during work. Its descriptor is close-on-exec.
        yield dict(info, waitedMs=int((time.monotonic() - started) * 1000))
    finally:
        try:
            if owner is not None:
                with _try_lock(directory) as turn, suppress(FileNotFoundError):
                    if turn and os.path.samestat(os.fstat(owner),
                                                os.stat(name, dir_fd=directory, follow_symlinks=False)):
                        os.unlink(name, dir_fd=directory)
        finally:
            if owner is not None:
                os.close(owner)
            os.close(directory)


def _hex(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)


def _id(name):
    return isinstance(name, str) and re.fullmatch("[a-z][a-z0-9_.-]{0,47}", name)


def _unique(items):
    data = dict(items)
    _require(len(data) == len(items), "duplicate_key")
    return data


def _recipe(job, root):
    path = job.recipe
    _require(path.is_absolute() and path.resolve(strict=True) == path and root not in path.parents
             and not any(workspace._exists(p / ".git") for p in path.parents), "external_recipe_required")
    pin = path.lstat()
    _require(pin.st_uid == os.geteuid() and not pin.st_mode & 0o022, "untrusted_recipe")
    recipe_id = _digest([str(path), workspace._stamp(pin)])
    raw = _read(path, 32768, pin)
    spec = json.loads(raw, object_pairs_hook=_unique)
    _require(type(spec) is dict
             and set(spec) - {"buildCacheSeconds", "cacheWorkingFiles"} == {"version", "build", "suites", "cacheSeconds"}
             and type(spec["version"]) is int and spec["version"] == 1
             and type(spec["suites"]) is list and 1 <= len(spec["suites"]) <= 8
             and type(spec["cacheSeconds"]) is int and 0 <= spec["cacheSeconds"] <= 86400,
             "invalid_recipe")
    lifetime = spec.get("buildCacheSeconds", 0)
    _require(type(lifetime) is int and 0 <= lifetime <= 86400 and not (lifetime and spec["cacheSeconds"])
             and ("cacheWorkingFiles" not in spec or (lifetime > 0 and type(spec["cacheWorkingFiles"]) is bool)),
             "invalid_build_cache")
    names = {"build"}
    for i, step in enumerate([spec["build"], *spec["suites"]]):
        fields = {"argv", "seconds", "memoryMiB"} | ({"name", "paths"} if i else {"output"})
        pin_key = "stdoutSha256" if i else "sha256"
        optional = {pin_key, "retries"} if i else {pin_key, "units"}
        _require(type(step) is dict and set(step) - optional == fields
                 and type(step["seconds"]) is int and 1 <= step["seconds"] <= 300
                 and type(step["memoryMiB"]) is int and 64 <= step["memoryMiB"] <= 2048,
                 "invalid_limits")
        _require(type(step.get("retries", 0)) is int and 0 <= step.get("retries", 0) <= 2, "invalid_retries")
        if spec["cacheSeconds"] or (lifetime and not i) or pin_key in step:
            _require(_hex(step.get(pin_key)), "output_pin_required")
        argv = step["argv"]
        _require(type(argv) is list and 1 <= len(argv) <= 48
                 and all(isinstance(a, str) and a.isprintable() and 0 < len(a.encode()) <= 512 for a in argv)
                 and (argv[0] in {"/usr/bin/" + tool for tool in sandbox.TOOLS}
                      or (i and argv[0] == "/artifact")), "invalid_command")
        if not i:
            _require(_id(step["output"]) and step["output"] != "home", "invalid_output")
            if "units" in step:
                _require(not (lifetime or spec["cacheSeconds"]), "conflicting_caches")
                compile_units.validate(step)
            continue
        _require(_id(step["name"]) and step["name"] not in names, "invalid_suite")
        names.add(step["name"])
        paths = step["paths"]
        _require(type(paths) is list and 1 <= len(paths) <= 32, "invalid_map")
        for item in paths:
            _require(isinstance(item, str) and item.isprintable() and 1 <= len(item.encode()) <= 256
                     and "\\" not in item and "*" not in item
                     and all(p not in ("", ".", "..", ".git") for p in item.removesuffix("/").split("/")),
                     "invalid_map")
    return spec, _sha(raw), recipe_id


def _suites(job, spec, working_set=None):
    _require(type(job.full) is bool and type(job.fresh) is bool and job.full == (job.base is None),
             "choose_full_or_base")
    suites = spec["suites"]
    if job.full:
        return suites, []
    _require(re.fullmatch("[0-9a-f]{%d}" % len(job.head), job.base), "invalid_base")
    try:
        _require(git(job.repo, "cat-file", "-t", job.base) == b"commit\n", "invalid_base")
        git(job.repo, "merge-base", "--is-ancestor", job.base, job.head)
    except ReviewError as error:
        if str(error) != "git_failed":
            raise
        raise ReviewError("invalid_base") from None
    raw = git(job.repo, "diff-tree", "-r", "-z", "--no-commit-id", "--name-only",
              "--no-renames", "--no-ext-diff", "--no-textconv", job.base, job.head, limit=8 << 20)
    changes = set(job.files) | {name.decode() for name in raw.split(b"\0") if name}
    if working_set:
        # Every working asset participates in suite selection, even if untracked.
        changes.update(working_set["assets"])
    _require(1 <= len(changes) <= source.MAX_FILES, "choose_full")
    if working_set:
        _require(all(name in working_set["assets"] or any(
            name.startswith(p) if p.endswith("/") else name == p for p in working_set["sources"])
            for name in changes), "change_outside_working_set")
    changed = sorted(changes)
    affected = set()
    for name in changed:
        matches = [suite["name"] for suite in suites
                   if any(name.startswith(p) if p.endswith("/") else name == p for p in suite["paths"])]
        _require(matches, "unmapped_change_choose_full")
        affected.update(matches)
    return [s for s in suites if s["name"] in affected], changed


def _selection(job):
    selection, edits = [], {}
    for name in sorted(job.files):
        data, pin = workspace._working(job.repo, name)
        edits[name] = data
        _require(sum(map(len, edits.values())) <= workspace.MAX_CHANGED_BYTES, "change_limit")
        selection.append(dict(pathSha256=_sha(name.encode()), identity=pin, sha256=_sha(data)))
    return selection, edits


def _valid_days(days):
    return type(days) is int and 1 <= days <= 3650


def _inputs(job, root, approved_assets=None, *, remote=False):
    """Keep local paths, command arguments and source bytes out of the evidence."""
    timed = job.quarantine_days is not None
    _require(not timed or _valid_days(job.quarantine_days) and not job.recheck and not remote,
             "invalid_quarantine_days")
    recheck = job.recheck or timed
    _require(type(job.recheck) is bool and (not recheck or job.full is True and not job.files),
             "recheck_needs_full_commit")
    if job.pool is None:
        _require(type(job.slots) is int and job.slots == 1 and type(job.wait) is int and job.wait == 0,
                 "pool_required")
    spec, recipe, recipe_id = _recipe(job, root)
    units = spec["build"].get("units")
    if sys.platform == "darwin":
        expected = Job(job.ticket, job.repo, job.head, job.recipe, full=True, fresh=True, recheck=job.recheck)
        _require(not remote and job == expected
                 and not units and not spec["cacheSeconds"] and not spec.get("buildCacheSeconds"),
                 "macos_requires_uncached_full_build")
    if units:
        _require(not remote and job.assets is None and not job.files, "local_committed_units_only")
    admin = workspace._checkout(job.repo)
    choice = assets.selection(job, root)
    _require(not remote or not choice, "local_working_set_only")
    manifest, entries = source.manifest(job.repo, job.head, paths=choice["sources"] if choice else None)
    if choice:
        manifest["workingSetSha256"] = choice["identity"]
    workspace._paths(entries)
    tracked = {name: length for name, _, _, length in entries}
    _require(len(job.files) <= workspace.MAX_CHANGES and len(set(job.files)) == len(job.files)
             and all(name in tracked for name in job.files), "invalid_selection")
    selection, edits = _selection(job)
    size = manifest["sourceBytes"] + sum(len(data) - tracked[name] for name, data in edits.items())
    _require(size <= source.MAX_TOTAL, "source_limit")
    suites, changed = _suites(job, spec, choice)
    snapshot = workspace._archive(job.repo, entries, edits)["artifactSha256"]
    if recheck:
        suites = [dict(s, retries=0) for s in suites]
    steps = [spec["build"], *suites]
    # A separate worker proves its own binaries and runtime. Its measurements
    # cannot be reused by an ordinary local job.
    platform = None if remote else backend().toolchain(steps)
    modules = [__file__, sandbox.__file__, source.__file__, workspace.__file__]
    if sys.platform == "darwin":
        modules.append(backend().__file__)
    if units:
        modules.append(compile_units.__file__)
    if job.assets is not None:
        modules.append(assets.__file__)
    runtime = _digest([_sha(Path(p).read_bytes()) for p in modules])
    summary = [dict(name=s.get("name", "build"), seconds=s["seconds"], memoryMiB=s["memoryMiB"],
                    tool=Path(s["argv"][0]).name, retries=s.get("retries", 0),
                    argvSha256=_digest(s["argv"]), expected=s.get("sha256", s.get("stdoutSha256"))) for s in steps]
    scope = dict(runner=runtime, source=manifest, admin=admin, selected=len(edits), selection=selection,
                 snapshotSha256=snapshot, base=job.base, full=job.full, fresh=job.full or job.fresh,
                 changed=len(changed), changedSha256=_digest(changed), recipeSha256=recipe, recipeFile=recipe_id,
                 output=spec["build"]["output"], platformSha256=_digest(platform), cacheSeconds=spec["cacheSeconds"],
                 buildCacheSeconds=spec.get("buildCacheSeconds", 0), steps=summary)
    if edits and not job.full and spec.get("cacheWorkingFiles"):
        scope["cacheWorkingFiles"] = True
    if units:
        # A reviewed recipe can change the expected final binary between
        # commits. All other settings must still match for object reuse.
        contract = dict(spec, build={k: v for k, v in spec["build"].items() if k != "sha256"})
        scope.update(objectInputs=compile_units.identifiers(spec["build"], entries),
                     objectContract=_digest(contract), objectSeconds=units["cacheSeconds"])
        if units.get("backend") == "ccache":
            scope["ccacheInputs"] = compile_units.identifiers(spec["build"], entries, candidates=True)
    if scope["buildCacheSeconds"] or units:
        scope["buildStore"] = _store_identity(root)
    if job.pool is not None:
        scope["resource"] = pool_info(job.pool, count=job.slots, wait=job.wait)
    if recheck:
        scope["recheck"] = True
    if timed:
        scope["quarantineDays"] = job.quarantine_days
    if approved_assets is not None:
        assets.check(job.assets, approved_assets, job.repo)
        scope["assets"] = approved_assets
    return scope, (entries, edits, steps, platform)


def _check_inputs(job, root, approved, steps, *, remote=False):
    """Recheck mutable inputs before launching any project tool or trusting a cached measurement."""
    if approved["buildCacheSeconds"] or "objectInputs" in approved:
        _require(_store_identity(root) == approved["buildStore"], "changed_build_store")
    if job.pool is not None:
        _require(pool_info(job.pool, count=job.slots, wait=job.wait) == approved["resource"], "changed_pool")
    _, recipe, recipe_id = _recipe(job, root)
    _require(recipe == approved["recipeSha256"] and recipe_id == approved["recipeFile"]
             and workspace._checkout(job.repo) == approved["admin"]
             and workspace.identity_of(job.repo, job.repo.stat()) == approved["source"]["checkout"]
             and git(job.repo, "rev-parse", "--verify", "HEAD").strip() == job.head.encode()
             and _selection(job)[0] == approved["selection"]
             and _digest(None if remote else backend().toolchain(steps)) == approved["platformSha256"],
             "changed_inputs")


def _cache_key(scope):
    # Deliberately exclude the checkout, ticket and individual task identity.
    # A measurement depends on the entire snapshot, including unaffected paths.
    key = [scope["generation"], scope["program"], scope["source"]["repository"],
           scope["runner"], scope["recipeSha256"], scope["platformSha256"],
           scope["snapshotSha256"], scope["steps"]]
    if scope.get("suiteResets"):
        key.append(scope["suiteResets"])
    if "quarantineDays" in scope:
        # A timed clearance must never seed the ordinary verdict cache.
        key.append(["quarantineDays", scope["quarantineDays"], scope["recheckAfter"]])
    if "assets" in scope:
        key.append(["assets", scope["assets"]])
    if "offload" in scope:
        key.append(["offload", scope["offload"]])
    return _digest(key)


def _store_identity(root):
    # Store bytes as bounded SQLite blobs in the existing private journal.
    # A repository never supplies a cache path, and no cache directory is mounted.
    _require(root.resolve(strict=True) == root, "noncanonical_operator")
    pins = []
    for path in (root, root / "operator.db"):
        source.session_host._private(path)
        pins.append(workspace.identity_of(path, path.lstat()))
    return _digest(pins)


def _build_key(scope):
    # Each approval pins its own checkout and file identities. Compare only
    # the sorted names and contents of the selection across checkouts.
    source_id = {k: v for k, v in scope["source"].items() if k != "checkout"}
    key = ["whitewh.build/1", scope["buildStore"], scope["installation"], scope["project"],
           scope["generation"], scope["program"], source_id, scope["snapshotSha256"],
           scope["recipeSha256"], scope["runner"], scope["platformSha256"],
           scope["steps"][0], scope["output"], scope["buildCacheSeconds"]]
    if scope["selected"]:
        key.append(["working-files/1", [[f["pathSha256"], f["sha256"]] for f in scope["selection"]]])
    if "assets" in scope:
        key.append(scope["assets"])
    return _digest(key)


def _cache_build(scope):
    return bool(scope.get("buildCacheSeconds") and not scope["cacheSeconds"]
                and not scope["full"] and (not scope["selected"] or scope.get("cacheWorkingFiles") is True))


def _build_reference(db, scope, ticket):
    """Check original evidence independently of mutable cache storage, also after eviction."""
    prior = _read_result(db, ticket, original=True)
    _require(prior["status"] == "applied" and prior["receipt"]["verdict"] == "pass"
             and _cache_build(prior["scope"]) and _build_key(prior["scope"]) == _build_key(scope),
             "invalid_build_origin")
    receipt = prior["receipt"]
    _require(receipt["artifactSha256"] == scope["steps"][0]["expected"], "invalid_build_origin")
    return dict(ticket=ticket, evidenceSha256=prior["evidenceSha256"], measuredAt=receipt["measuredAt"],
                artifactSha256=receipt["artifactSha256"], artifactBytes=receipt["artifactBytes"])


def _build_offer(db, scope):
    if not _cache_build(scope) or scope["fresh"] or not _exists(db, "whitewh_builds"):
        return None, None
    row = db.execute("""SELECT ticket, CASE WHEN typeof(artifact)='blob'
        AND length(artifact) BETWEEN 1 AND ? THEN artifact END FROM whitewh_builds WHERE key=?""",
        (sandbox.MAX_ARTIFACT, _build_key(scope))).fetchone()
    if not row:
        return None, None
    ticket, raw = row
    ref = _build_reference(db, scope, ticket)
    if not 0 <= time.time() - ref["measuredAt"] <= scope["buildCacheSeconds"]:
        return None, None
    _require(raw and len(raw) == ref["artifactBytes"] and _sha(raw) == ref["artifactSha256"],
             "corrupt_build_cache")
    return ref, raw


def _store_build(db, scope, record, raw):
    """Publish with the receipt. Only an applied notification makes the entry usable."""
    _require(raw and len(raw) == record["artifactBytes"] <= sandbox.MAX_ARTIFACT
             and _sha(raw) == record["artifactSha256"] == scope["steps"][0]["expected"], "changed_artifact")
    db.execute("""CREATE TABLE IF NOT EXISTS whitewh_builds(
        key TEXT PRIMARY KEY, ticket TEXT UNIQUE NOT NULL, artifact BLOB NOT NULL)""")
    db.execute("INSERT INTO whitewh_builds VALUES(?,?,?)", (_build_key(scope), scope["ticket"], raw))
    db.execute("""DELETE FROM whitewh_builds WHERE rowid NOT IN
        (SELECT rowid FROM whitewh_builds ORDER BY rowid DESC LIMIT ?)""", (BUILD_CACHE_SLOTS,))


def _object_key(scope, index):
    kind = "whitewh.ccache/1" if "ccacheInputs" in scope else "whitewh.object/1"
    inputs = scope.get("ccacheInputs", scope["objectInputs"])
    return _digest([kind, scope["buildStore"], scope["installation"], scope["project"],
                    scope["generation"], scope["program"], scope["source"]["repository"], scope["runner"],
                    scope["platformSha256"], scope["objectContract"], index, inputs[index]])


def _object_origin(db, scope, index, ticket):
    # Read a first-generation receipt. Eviction cannot invalidate history.
    prior = _read_result(db, ticket, original=True)
    _require(prior["status"] == "applied" and prior["receipt"]["verdict"] == "pass"
             and "objectInputs" in prior["scope"] and index < len(prior["scope"]["objectInputs"])
             and _object_key(prior["scope"], index) == _object_key(scope, index), "invalid_object_origin")
    ref = dict(ticket=ticket, measuredAt=prior["receipt"]["measuredAt"],
               evidenceSha256=prior["evidenceSha256"], sha256=prior["receipt"]["objects"][index])
    if "ccacheInputs" in scope:
        ref["entrySha256"] = prior["receipt"]["ccacheEntries"][index]
        _require(_hex(ref["entrySha256"]), "invalid_object_origin")
    return ref


@dataclass(frozen=True)
class _ObjectBatch:
    """Verified private copies. Eviction after admission cannot undo a test."""
    admitted: int
    data: dict
    offers: list


def _objects(db, scope):
    offers = [None] * len(scope["objectInputs"])
    now = time.time()
    objects = _ObjectBatch(int(now), {}, offers)
    if scope["fresh"] or not _exists(db, "whitewh_objects"):
        return offers, objects
    for i in range(len(offers)):
        row = db.execute("""SELECT ticket, CASE WHEN typeof(object)='blob' AND length(object)
            BETWEEN 1 AND ? THEN object END FROM whitewh_objects WHERE key=?""",
            (compile_units.MAX_OBJECT, _object_key(scope, i))).fetchone()
        if row is None:
            continue
        ticket, raw = row
        ref = _object_origin(db, scope, i, ticket)
        if 0 <= now - ref["measuredAt"] <= scope["objectSeconds"]:
            _require(raw and _sha(raw) == ref.get("entrySha256", ref["sha256"]), "corrupt_object")
            offers[i], objects.data[i] = ref, raw
    return offers, objects


def _check_objects(db, scope, record, original):
    rows = scope.get("objectReuse")
    ccache = "ccacheInputs" in scope
    measured = "objects" in record
    _require(("ccacheHits" in record) == ("ccacheEntries" in record) == (ccache and measured),
             "invalid_ccache_evidence")
    if "objectInputs" not in scope:
        _require(rows is None and not measured and not ccache, "invalid_object_evidence")
        return
    _require(type(rows) is list and 2 <= len(rows) == len(scope["objectInputs"]) <= 8
             and not (scope["buildCacheSeconds"] or scope["cacheSeconds"])
             and not (scope["selected"] or scope["reuse"] or scope.get("buildReuse") or "offload" in scope)
             and (not any(rows) or not (original or scope["fresh"])), "invalid_object_reuse")
    if ccache:
        _require(type(scope["ccacheInputs"]) is list and len(scope["ccacheInputs"]) == len(rows)
                 and all(map(_hex, scope["ccacheInputs"])), "invalid_ccache_evidence")
        if measured:
            hits, entries = record["ccacheHits"], record["ccacheEntries"]
            _require(type(hits) is list and type(entries) is list and len(hits) == len(entries) == len(rows)
                     and all(type(hit) is bool and (not hit or row is not None) for hit, row in zip(hits, rows))
                     and all(pin is None or (_hex(pin) and not any(rows)) for pin in entries),
                     "invalid_ccache_evidence")
    if measured or record["verdict"] == "pass":
        values = record.get("objects")
        _require(type(values) is list and len(values) == len(rows) and all(map(_hex, values)),
                 "invalid_object_digests")
    for i, row in enumerate(rows):
        if row is None:
            continue
        _require(type(row) is dict and row and row == _object_origin(db, scope, i, row["ticket"])
                 and 0 <= record["measuredAt"] - row["measuredAt"] <= scope["objectSeconds"]
                 and (not measured or (ccache and not hits[i]) or record["objects"][i] == row["sha256"]),
                 "invalid_object_reuse")


def _save_objects(db, scope, objects, record):
    db.execute("""CREATE TABLE IF NOT EXISTS whitewh_objects(
        key TEXT PRIMARY KEY, ticket TEXT NOT NULL, object BLOB NOT NULL)""")
    for i in range(len(scope["objectInputs"])):
        if "ccacheInputs" in scope:
            pin = record["ccacheEntries"][i]
            if pin is None:
                continue
            _require(i in objects and _sha(objects[i]) == pin, "corrupt_object")
        raw = objects[i]
        _require(0 < len(raw) <= compile_units.MAX_OBJECT, "invalid_object_size")
        db.execute("INSERT OR REPLACE INTO whitewh_objects VALUES(?,?,?)",
                   (_object_key(scope, i), scope["ticket"], raw))
    db.execute("""DELETE FROM whitewh_objects WHERE rowid NOT IN
        (SELECT rowid FROM whitewh_objects ORDER BY rowid DESC LIMIT 16)""")


def clear_build_cache(host):
    with host._lock(seconds=1), host.db:
        _store_identity(host.root)
        host.db.execute("BEGIN IMMEDIATE")
        count = host.db.execute("DELETE FROM whitewh_builds").rowcount if _exists(host.db, "whitewh_builds") else 0
        if _exists(host.db, "whitewh_objects"):
            count += host.db.execute("DELETE FROM whitewh_objects").rowcount
        return dict(cleared=count)


def _exists(db, name):
    return db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?", (name,)).fetchone()


def _row(db, ticket):
    validate_ticket(ticket)
    if _exists(db, "whitewh_runs"):
        return db.execute("SELECT * FROM whitewh_runs WHERE ticket=?", (ticket,)).fetchone()


def _check_attempts(scope, record):
    suites = {step["name"] for step in scope["steps"][1:]}
    if scope.get("recheck") or scope.get("quarantine"):
        held = scope.get("quarantine")
        _require(scope.get("recheck") is True and scope["full"] and not scope["selected"]
                 and type(held) is dict and held and held.keys() <= suites
                 and not any(step.get("retries") for step in scope["steps"]), "invalid_recheck")
    if "quarantineDays" in scope or "recheckAfter" in scope:
        after = scope.get("recheckAfter")
        # A recorded decision remains verifiable even if the wall clock moves backwards.
        _require(scope.get("recheck") and "offload" not in scope and _valid_days(scope.get("quarantineDays"))
                 and type(after) is dict and after.keys() == scope["quarantine"].keys()
                 and type(record["measuredAt"]) is int
                 and all(type(t) is int and 0 < t <= record["measuredAt"] for t in after.values()),
                 "invalid_quarantine_time")
    for i, step in enumerate(record["steps"]):
        if "attempts" not in step and step["state"] != "flaky":
            continue
        tries = step.get("attempts")
        _require(record["verdict"] == "fail" and i == len(record["steps"]) - 1
                 and 0 < i < len(scope["steps"]) and step["name"] == scope["steps"][i]["name"]
                 and type(tries) is list and 2 <= len(tries) <= 1 + scope["steps"][i].get("retries", 0)
                 and all(t["state"] == "failed" and 1 <= t["exit"] <= 125 for t in tries[:-1]),
                 "invalid_retry")
        last = tries[-1]
        if last["state"] == "passed":
            expected = scope["steps"][i]["expected"]
            _require(step["state"] == "flaky" and last["exit"] == 0
                     and (expected is None or expected == last["stdoutSha256"]), "invalid_retry")
        else:
            _require(step["state"] == last["state"] and step["state"] in
                     ("failed", "timeout", "crashed", "output_limit", "wrong_output"), "invalid_retry")


def worker_request(scope, key):
    target = scope["offload"]
    request = dict(version=1, request=key, scopeSha256=_digest(scope), snapshotSha256=scope["snapshotSha256"],
                   recipeSha256=scope["recipeSha256"], expires=target["expires"], workerSha256=target["workerSha256"],
                   suites=[step["name"] for step in scope["steps"][1:]])
    # Keep old Linux records reproducible, including their original evidence digests.
    if "platform" in target:
        _require(target["platform"] in ("linux", "macos"), "invalid_worker_platform")
        request.update(version=2, platform=target["platform"])
    return request


def _check_worker(scope, record):
    _require(("offload" in scope) == ("offload" in record), "missing_worker_evidence")
    if "offload" not in scope:
        return
    binding = record["offload"]
    target = scope["offload"]
    fields = {"workerScopeSha256", "evidenceSha256", "platformSha256", "resourceWaitMs"}
    if "platform" in target:
        fields.add("platform")
    _require(scope["full"] and not scope["selected"] and not scope["reuse"] and not scope["buildReuse"]
             and not scope["cacheSeconds"] and not scope["buildCacheSeconds"]
             and type(binding) is dict and set(binding) == fields
             and all(_hex(binding[k]) for k in ("workerScopeSha256", "evidenceSha256", "platformSha256"))
             and type(binding["resourceWaitMs"]) is int and binding["resourceWaitMs"] >= 0
             and _hex(target["workerSha256"]) and record["measuredAt"] < target["expires"], "invalid_worker")
    # The compact stored record must still reconstruct exactly the receipt
    # witnessed on the worker, including every attempt and queue timing.
    request = worker_request(scope, record["request"])
    original = dict(version=request["version"], request=request,
                    workerSha256=target["workerSha256"], workerScopeSha256=binding["workerScopeSha256"],
                    platformSha256=binding["platformSha256"], resourceWaitMs=binding["resourceWaitMs"])
    if request["version"] == 2:
        _require(binding.get("platform") == request["platform"], "invalid_worker_platform")
        original["platform"] = request["platform"]
    original.update({k: record[k] for k in ("artifactSha256", "artifactBytes", "steps", "verdict", "measuredAt")})
    _require(_digest(original) == binding["evidenceSha256"], "changed_worker_evidence")


def _notification(request, attempt):
    # Keep the original request and receipt intact. A replacement can
    # notify only the same payload after an authenticated absence.
    return request if attempt == 0 else _digest(["whitewh.build.notify/1", request, attempt])[:32]


def _read_result(db, ticket, *, original=False):
    row = _row(db, ticket)
    if not row:
        return dict(status="missing")
    scope = json.loads(row["scope"], object_pairs_hook=_unique)
    validate_ticket(row["request"])
    _require(scope["ticket"] == ticket and canonical(scope) == row["scope"] and _digest(scope) == row["approved"]
             and scope["selected"] == len(scope["selection"]) and (not scope["full"] or scope["fresh"])
             and (not scope.get("requiresFreshBuild") or scope["fresh"])
             and (not scope.get("requiresLanding") or scope["full"] and not scope["selected"])
             and row["measured"] == (not scope["reuse"]) and row["cache_key"] == _cache_key(scope), "changed_approval")
    install = db.execute("SELECT generation,project,package FROM control ORDER BY seq LIMIT 1").fetchone()
    package = scope.get("package", source.DEFAULT_PACKAGE)
    _require(install and tuple(install) == (scope["installation"], scope["project"], package),
             "wrong_installation")
    result = dict(status="unconfirmed", request=row["request"], scope=scope, scopeSha256=row["approved"])
    proof = db.execute("SELECT * FROM whitewh_receipts WHERE ticket=?", (ticket,)).fetchone()
    if not proof:
        return result
    record = json.loads(proof["receipt"], object_pairs_hook=_unique)
    evidence = _digest(record)
    _require(canonical(record) == proof["receipt"] and record["request"] == row["request"]
             and record["scopeSha256"] == row["approved"]
             and ("resource" in scope) == ("resourceWaitMs" in record)
             and record["verdict"] in ("pass", "fail")
             and proof["payload"] == f"{ticket} {record['verdict']} {evidence}", "changed_receipt")
    _check_worker(scope, record)
    _check_attempts(scope, record)
    _check_objects(db, scope, record, original)
    build = scope.get("buildReuse")
    if build is not None:
        _require(not original and not scope["reuse"] and not scope["fresh"] and _cache_build(scope)
                 and build == _build_reference(db, scope, build["ticket"])
                 and record["steps"] and record["steps"][0] == {"name": "build", "state": "reused"}
                 and 0 <= record["measuredAt"] - build["measuredAt"] <= scope["buildCacheSeconds"]
                 and all(record[k] == build[k] for k in ("artifactSha256", "artifactBytes")),
                 "invalid_build_reuse")
    if scope["reuse"]:
        _require(not original and not scope["fresh"] and scope["cacheSeconds"] and not record["steps"],
                 "invalid_reuse")
        prior = _read_result(db, scope["reuse"]["ticket"], original=True)
        _require(prior["status"] == "applied" and prior["receipt"]["verdict"] == record["verdict"] == "pass"
                 and prior["evidenceSha256"] == scope["reuse"]["evidenceSha256"]
                 and _cache_key(prior["scope"]) == row["cache_key"]
                 and all(prior["receipt"][k] == record[k] for k in ("artifactSha256", "artifactBytes", "measuredAt")),
                 "invalid_reuse")
    elif record["verdict"] == "pass":
        _require(_hex(record["artifactSha256"]) and 0 < record["artifactBytes"] <= sandbox.MAX_ARTIFACT
                 and len(scope["steps"]) == len(record["steps"]) >= 2, "invalid_pass")
        for i, (step, outcome) in enumerate(zip(scope["steps"], record["steps"])):
            if not i and build is not None:
                continue
            actual = outcome["stdoutSha256"] if i else record["artifactSha256"]
            _require(step["name"] == outcome["name"] and outcome["state"] == "passed" and outcome["exit"] == 0
                     and (step["expected"] is None or step["expected"] == actual), "invalid_pass")
    result.update(receipt=record, evidenceSha256=evidence)
    if _exists(db, "notifications"):
        previous = None
        for attempt in range(4):
            request = _notification(row["request"], attempt)
            note = db.execute("SELECT * FROM notifications WHERE request=?", (request,)).fetchone()
            journal = [tuple(r) for r in db.execute("""SELECT outcome,generation,input_digest FROM control
                WHERE request=? AND action='notify' ORDER BY seq LIMIT 3""", (request,))]
            if not note:
                # Preserve the cache reader's distinction between an
                # unconfirmed origin and a substituted receipt. A journal
                # without its notification never proves non-admission.
                if journal:
                    result.update(status="unconfirmed", missingNotification=True)
                previous = None
                continue
            _require(not attempt or previous == "refused", "changed_notification")
            _require(note["activation"] == scope["generation"] and note["digest"] == _sha(proof["payload"].encode())
                     and note["status"] in ("applied", "unknown", "stale", "refused"), "changed_notification")
            result["status"] = previous = note["status"]
            if attempt:
                result["notificationAttempt"] = attempt + 1
            states = ["unknown"] + ([] if note["status"] == "unknown" else [note["status"]])
            expected = [(state, scope["generation"], note["digest"]) for state in states]
            _require(journal == expected, "changed_notification")
    return result


def _due(old, days):
    measured = old["receipt"].get("measuredAt")
    _require(old["status"] == "applied" and type(measured) is int and measured > 0, "invalid_quarantine_time")
    return measured + days * 86400


def _suite_state(db, scope, *, after=None):
    """Consult only selected suites, and authenticate both sides of any release."""
    held, resets = {}, {}
    if not _exists(db, "whitewh_flakes"):
        return held, resets
    repo = scope["source"]["repository"]
    for step in scope["steps"][1:]:
        name = step["name"]
        row = db.execute("SELECT ticket,recheck FROM whitewh_flakes WHERE repository=? AND suite=?",
                         (repo, name)).fetchone()
        if not row:
            continue
        ticket, recheck = row
        old = _read_result(db, ticket)
        _require(old.get("receipt") and old["scope"]["source"]["repository"] == repo
                 and old["receipt"]["verdict"] == "fail"
                 and any(s["name"] == name and s["state"] == "flaky" for s in old["receipt"]["steps"]),
                 "changed_quarantine")
        episode = dict(ticket=ticket, evidenceSha256=old["evidenceSha256"])
        if recheck:
            clean = _read_result(db, recheck)
            _require(clean.get("receipt") and clean["scope"]["source"]["repository"] == repo
                     and clean["scope"].get("quarantine", {}).get(name) == episode
                     and clean["receipt"]["verdict"] == "pass", "changed_recheck")
            if "quarantineDays" in clean["scope"]:
                _require(clean["scope"]["recheckAfter"][name] == _due(old, clean["scope"]["quarantineDays"]),
                         "changed_recheck")
            if clean["status"] == "applied":
                resets[name] = recheck
                continue
        held[name] = episode
        if after is not None:
            after[name] = _due(old, scope["quarantineDays"])
    return held, resets


def _review_suites(db, scope):
    """All selected holds must be due. Time never releases a suite by itself."""
    after = {} if "quarantineDays" in scope else None
    held, resets = _suite_state(db, scope, after=after)
    if after:
        _require(time.time() >= max(after.values()), "quarantine_not_due")
    return held, resets, after


def _check_suite_state(db, scope):
    _require(_review_suites(db, scope) == (scope.get("quarantine", {}), scope.get("suiteResets", {}),
                                           scope.get("recheckAfter")), "changed_quarantine")


def _remember_suites(db, scope, record):
    """Journal with the measurement. A clean candidate takes effect only after notification."""
    repo, ticket = scope["source"]["repository"], scope["ticket"]
    if scope.get("recheck") and record["verdict"] == "pass":
        for name, old in scope["quarantine"].items():
            saved = db.execute("UPDATE whitewh_flakes SET recheck=? WHERE repository=? AND suite=? AND ticket=?",
                               (ticket, repo, name, old["ticket"]))
            _require(saved.rowcount == 1, "changed_quarantine")
    for step in record["steps"]:
        if step["state"] == "flaky":
            db.execute("""CREATE TABLE IF NOT EXISTS whitewh_flakes(
                repository TEXT, suite TEXT, ticket TEXT NOT NULL, recheck TEXT,
                PRIMARY KEY(repository,suite))""")
            db.execute("INSERT OR REPLACE INTO whitewh_flakes VALUES(?,?,?,NULL)", (repo, step["name"], ticket))


def verified(host, ticket):
    """Read an applied pass while the caller owns the operator lock. Never mutate or acquire it."""
    result = _read_result(host.db, ticket)
    _require(result["status"] == "applied" and result["receipt"]["verdict"] == "pass", "no_applied_pass")
    scope = result["scope"]
    held, resets = _suite_state(host.db, scope)
    expected = dict(scope.get("suiteResets", {}))
    expected.update({name: ticket for name in scope.get("quarantine", {})})
    _require(not held and resets == expected, "suite_quarantined")
    install = host.db.execute("SELECT * FROM installation").fetchone()
    _require(install["generation"] == host.generation == scope["generation"] and install["state"] == "active"
             and install["expires"] > time.time() and time.monotonic() < host._until
             and install["digest"] == _sha(install["program"]) == scope["program"]
             and source.package_for(host) == scope.get("package", source.DEFAULT_PACKAGE)
             and source.reviewed_program(host, install["program"]) and not source.session_update.pending(host)
             and not host.unsettled(), "stale_generation")
    info = {key: scope[key] for key in ("installation", "project", "generation", "program", "ticket",
            "task", "attempt", "selected", "full", "snapshotSha256", "recipeSha256")}
    info.update({key: scope["source"][key] for key in ("repository", "head", "tree")})
    if "assets" in scope:
        info["assetsSha256"] = scope["assets"]["manifestSha256"]
    return dict(info, artifactSha256=result["receipt"]["artifactSha256"], evidenceSha256=result["evidenceSha256"])


def _reuse(db, scope):
    if scope["fresh"] or not scope["cacheSeconds"] or not _exists(db, "whitewh_runs"):
        return None
    row = db.execute("""SELECT ticket FROM whitewh_runs WHERE cache_key=? AND measured=1
                        ORDER BY rowid DESC LIMIT 1""", (_cache_key(scope),)).fetchone()
    if row:
        prior = _read_result(db, row[0], original=True)
        if (prior["status"] == "applied" and prior["receipt"]["verdict"] == "pass"
                and 0 <= time.time() - prior["receipt"]["measuredAt"] <= scope["cacheSeconds"]):
            return dict(ticket=row[0], evidenceSha256=prior["evidenceSha256"])


class MissingTools(ReviewError):
    """Keep the CLI code and bind the local finding to the inspected inputs."""

    def __init__(self, gate, inputs, names):
        super().__init__("missing_tools_" + "_".join(names))
        self.gate_digest = _digest(gate)
        self.recipe = inputs["recipeSha256"], inputs["recipeFile"]
        self.source = inputs["source"]
        self.names = tuple(names)
        self.suites = tuple(s["name"] for s in inputs["steps"][1:])


def _prepare(host, job, stack=None, *, remote=False):
    _require(sys.platform in ("linux", "darwin"), "unsupported_host")
    with host._lock(seconds=1):
        gate = source.gate(host, job.ticket, measured=True)
    if gate.get("requiresLanding"):
        _require(job.full is True and not job.files, "need_full_committed_run")
    if gate.get("requiresFreshBuild"):
        _require(job.full is True or job.fresh is True, "need_fresh_phase_build")
    if remote:
        inputs, data = _inputs(job, host.root, remote=True)
    else:
        inputs, data = _inputs(job, host.root)
        if data[-1]["missing"]:
            raise MissingTools(gate, inputs, data[-1]["missing"])
    source.check_commit(gate.get("reviewCommit"), inputs["source"], edits=job.files, base=job.base)
    handles = {}
    if job.assets is not None:
        if "workingSetSha256" in inputs["source"]:
            _require(not gate.get("reviewCommit") and not gate.get("requiresLanding"), "need_full_committed_run")
        inputs["assets"], handles = assets.review(job, host.root, stack)
        _require(inputs["assets"].get("workingSetSha256") == inputs["source"].get("workingSetSha256"),
                 "changed_assets")
    scope = dict(gate, **inputs)
    with host._lock(seconds=1):
        _require(source.gate(host, job.ticket, measured=True) == gate, "changed_gate")
        held, resets, after = _review_suites(host.db, scope)
        if held:
            _require(scope.get("recheck"), "suite_quarantined")
            scope["quarantine"] = held
            if after:
                scope["recheckAfter"] = after
        else:
            _require(not scope.get("recheck"), "nothing_quarantined")
        if resets:
            scope["suiteResets"] = resets
        scope["reuse"] = _reuse(host.db, scope)
        scope["buildReuse"], _ = _build_offer(host.db, scope)
        if "objectInputs" in scope:
            scope["objectReuse"], _ = _objects(host.db, scope)
    return dict(scope=scope, scopeSha256=_digest(scope)), gate, inputs, data, handles


def plan(host, job):
    return _prepare(host, job)[0]


class AdmissionExpired(ReviewError):
    """The runner transaction ended before recording a build."""


def _reserve(host, scope, expected, gate, *, deadline=None, on_reserve=None):
    request = secrets.token_hex(16)
    # A reviewed automatic policy may already have consumed the attempt.
    with host._lock(seconds=source.SETTLE_SECONDS if deadline else 1), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        _require(source.gate(host, scope["ticket"], measured=True) == gate
                 and _reuse(host.db, scope) == scope["reuse"], "changed_gate")
        _check_suite_state(host.db, scope)
        if scope["buildCacheSeconds"] or "objectInputs" in scope:
            _require(_store_identity(host.root) == scope["buildStore"], "changed_build_store")
        offer, artifact = _build_offer(host.db, scope)
        _require(offer == scope["buildReuse"], "changed_build_cache")
        if "objectInputs" in scope:
            reuse, artifact = _objects(host.db, scope)
            _require(reuse == scope["objectReuse"], "changed_object_cache")
            if _exists(host.db, "whitewh_objects"):
                for i, ref in enumerate(reuse):
                    if ref is None:
                        host.db.execute("DELETE FROM whitewh_objects WHERE key=?", (_object_key(scope, i),))
        host.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_runs(
            ticket TEXT PRIMARY KEY, request TEXT UNIQUE NOT NULL, scope BLOB NOT NULL,
            approved TEXT NOT NULL, cache_key TEXT NOT NULL, measured INTEGER NOT NULL)""")
        host.db.execute("CREATE INDEX IF NOT EXISTS whitewh_input ON whitewh_runs(cache_key,measured)")
        host.db.execute("CREATE INDEX IF NOT EXISTS whitewh_note ON control(request) WHERE action='notify'")
        host.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_receipts(
            ticket TEXT PRIMARY KEY, receipt BLOB NOT NULL, payload TEXT NOT NULL)""")
        _require(not _row(host.db, scope["ticket"]) and not source._row(host.db, scope["ticket"]), "already_reserved")
        row = (scope["ticket"], request, canonical(scope), expected, _cache_key(scope), not scope["reuse"])
        if "offload" in scope:
            _require(time.time() < scope["offload"]["expires"] and time.monotonic() < host._until,
                     "invalid_expiry")
        if on_reserve is not None:
            # Commit the desktop approval use and its unique ticket together.
            on_reserve()
        if deadline is not None:
            # The operator lock and artifact verification can outlast an
            # earlier check. Check both clocks at admission under the lock.
            until, end = deadline
            if not (time.time() < until and time.monotonic() < min(host._until, end)):
                raise AdmissionExpired("deadline")
        host.db.execute("INSERT INTO whitewh_runs VALUES(?,?,?,?,?,?)", row)
        if not offer and _cache_build(scope) and _exists(host.db, "whitewh_builds"):
            # A fresh attempt invalidates the previous output, even on failure.
            host.db.execute("DELETE FROM whitewh_builds WHERE key=?", (_build_key(scope),))
    return request, artifact


def _pin(path):
    info = path.lstat()
    return (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def _attempts(step, execute, *, clock=None):
    """Only explicit retries of ordinary test exits. They can diagnose a failure, never erase it."""
    retries = step.get("retries", 0)
    if not retries:
        return execute()
    clock = clock or time.monotonic
    started = clock()
    deadline = started + step["seconds"]
    attempts = []
    for _ in range(retries + 1):
        outcome, _ = execute(deadline=deadline)
        attempts.append(outcome)
        if (outcome["state"] != "failed" or not 1 <= outcome["exit"] <= 125
                or clock() >= deadline):
            break
    if len(attempts) == 1:
        return outcome, b""
    state = "flaky" if outcome["state"] == "passed" else outcome["state"]
    return dict(state=state, attempts=attempts, durationMs=int((clock() - started) * 1000)), b""


def _measure(host, job, gate, inputs, data, cached, handles):
    entries, edits, steps, platform = data
    measured = dict(verdict="fail", steps=[], artifactSha256=None, artifactBytes=0, measuredAt=int(time.time()))
    if "objectInputs" in inputs:
        measured["measuredAt"] = cached.admitted
    with tempfile.TemporaryDirectory(prefix="whitewh-run-", dir=Path("/tmp").resolve(strict=True)) as scratch:
        root = Path(scratch)
        tree, artifact = root / "source", root / "artifact"
        tree.mkdir(mode=0o700)
        parents, pins = {tree}, {}
        for name, mode, base in workspace._blobs(job.repo, entries):
            raw = edits.get(name, base)
            path = tree / name
            path.parent.mkdir(parents=True, exist_ok=True)
            parents.update(p for p in path.parents if p.is_relative_to(tree))
            with path.open("xb") as stream:
                stream.write(raw)
            path.chmod(mode)
            os.utime(path, (1, 1))
            _require(_read(path, source.MAX_BLOB) == raw, "changed_snapshot")
            pins[path] = _pin(path)
        # Pin the complete namespace too. A new file changes its parent's ctime.
        for folder in parents:
            folder.chmod(0o755)
            os.utime(folder, (1, 1))
            pins[folder] = _pin(folder)

        # Retries and compilation units still share their step budget.
        # Pause that clock only while acquiring the journal lease. The
        # installation deadline and every gate check use the real clocks.
        waited = 0.0

        def clock():
            return time.monotonic() - waited

        def verify():
            nonlocal waited
            _check_inputs(job, host.root, inputs, steps)
            if handles:
                assets.check(job.assets, inputs["assets"], job.repo)
            before = time.monotonic()
            with host._lock(seconds=source.SETTLE_SECONDS):
                waited += time.monotonic() - before
                _require(source.gate(host, job.ticket, measured=True) == gate, "changed_gate")

        hits, new_entries = [], {}

        def compile_one(folder, partial, deadline):
            verify()
            _require(all(_pin(p) == pin for p, pin in pins.items()), "changed_snapshot")
            result, raw = sandbox.execute(platform, folder, partial, deadline=deadline + waited)
            if "ccache" in partial and result["state"] == "passed":
                index = len(hits)
                hit, entry = result.pop("ccacheHit"), result.pop("ccacheEntry")
                if hit:
                    ref = cached.offers[index]
                    _require(ref and _sha(raw) == ref["sha256"], "changed_cached_object")
                if entry and not any(cached.offers):
                    new_entries[index] = entry
                hits.append(hit)
            return result, raw

        def execute(**options):
            verify()
            if "deadline" in options:
                options["deadline"] += waited
            if handles:
                options["assets"] = handles
            if i:
                _require(_pin(artifact) == pins[artifact] and
                         _sha(_read(artifact, sandbox.MAX_ARTIFACT)) == measured["artifactSha256"], "changed_artifact")
            if hit:
                result, output = dict(state="reused"), cached
            elif not i and "units" in step:
                result, output, objects = compile_units.build(step, tree, cached.data, compile_one, clock=clock)
                if objects:
                    measured["objects"] = [_sha(objects[j]) for j in range(len(inputs["objectInputs"]))]
                    if "ccacheInputs" in inputs:
                        measured["ccacheHits"] = hits
                        measured["ccacheEntries"] = [_sha(new_entries[j]) if j in new_entries else None
                                                     for j in range(len(objects))]
                        cached.data.update(new_entries)
                    else:
                        cached.data.update(objects)
            else:
                result, output = backend().execute(platform, tree, step, artifact if i else None, **options)
            _require(all(_pin(p) == pin for p, pin in pins.items()), "changed_snapshot")
            return result, output

        for i, step in enumerate(steps):
            hit = not i and cached is not None and "units" not in step
            result, output = _attempts(step, execute, clock=clock)
            result["name"] = step.get("name", "build")
            measured["steps"].append(result)
            if not hit and result["state"] != "passed":
                return measured, None
            if not i:
                _require(0 < len(output) <= sandbox.MAX_ARTIFACT, "missing_artifact")
                digest = _sha(output)
                measured.update(artifactSha256=digest, artifactBytes=len(output))
                if step.get("sha256", digest) != digest:
                    result["state"] = "wrong_artifact"
                    return measured, None
                with artifact.open("xb") as stream:
                    stream.write(output)
                artifact.chmod(0o500)
                os.utime(artifact, (1, 1))
                pins[artifact] = _pin(artifact)
                pins[root] = _pin(root)
        raw = _read(artifact, sandbox.MAX_ARTIFACT)
        _require(_sha(raw) == measured["artifactSha256"], "changed_artifact")
        measured["verdict"] = "pass"
        return measured, raw


def run(host, job, expected, *, authorize=None, deadline=None, on_reserve=None):
    with ExitStack() as stack:
        waited = None
        if job.pool is not None:
            review = plan(host, job)
            _require(review["scopeSha256"] == expected, "different_proposal")
            # Wait without holding operator locks or allocating any staged assets.
            lease = stack.enter_context(slots(job.pool, count=job.slots, wait=job.wait))
            waited = lease.pop("waitedMs")
            _require(lease == review["scope"]["resource"], "changed_pool")
        return _run(host, job, expected, stack, waited, authorize=authorize, deadline=deadline, on_reserve=on_reserve)


def _run(host, job, expected, stack, waited=None, *, authorize=None, deadline=None, on_reserve=None):
    proposal, gate, inputs, data, handles = _prepare(host, job, stack)
    _require(proposal["scopeSha256"] == expected, "different_proposal")
    scope = proposal["scope"]
    # Exercise the actual descriptor transport without loading any project code.
    backend().execute(data[-1], **({"assets": handles} if handles else {}))
    _check_inputs(job, host.root, inputs, data[2])
    if authorize is not None:
        authorize()
    if handles:
        assets.check(job.assets, scope["assets"], job.repo)
    request, cached = _reserve(host, scope, expected, gate, deadline=deadline, on_reserve=on_reserve)
    if scope["reuse"]:
        prior = _read_result(host.db, scope["reuse"]["ticket"], original=True)
        _require(prior["status"] == "applied" and prior["evidenceSha256"] == scope["reuse"]["evidenceSha256"],
                 "changed_measurement")
        record = dict(prior["receipt"], steps=[])
    else:
        record, output = _measure(host, job, gate, inputs, data, cached, handles)
    _require(_inputs(job, host.root, scope.get("assets"))[0] == inputs, "changed_inputs")
    record.pop("resourceWaitMs", None)  # A reused verdict cannot inherit another ticket's queue time.
    if waited is not None:
        record["resourceWaitMs"] = waited
    record.update(request=request, scopeSha256=expected)
    payload = f"{job.ticket} {record['verdict']} {_digest(record)}"
    with host._lock(seconds=source.SETTLE_SECONDS), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        _require(source.gate(host, job.ticket, measured=True) == gate, "changed_gate")
        _check_suite_state(host.db, scope)
        if scope["reuse"]:
            _require(_reuse(host.db, scope) == scope["reuse"], "changed_measurement")
        elif scope["buildReuse"]:
            _require(_build_offer(host.db, scope)[0] == scope["buildReuse"], "changed_build_cache")
        elif _cache_build(scope) and record["verdict"] == "pass":
            _store_build(host.db, scope, record, output)
        if ("objectInputs" in scope and "quarantineDays" not in scope
                and record["verdict"] == "pass" and not any(scope["objectReuse"])):
            _save_objects(host.db, scope, cached.data, record)
        host.db.execute("INSERT INTO whitewh_receipts VALUES(?,?,?)", (job.ticket, canonical(record), payload))
        saved = _read_result(host.db, job.ticket)
        _require(saved["scope"] == scope and saved["receipt"] == record, "changed_reservation")
        _remember_suites(host.db, scope, record)
    host.notify(request, payload)
    return status(host.root, job.ticket)


@contextmanager
def _reader(root):
    source.session_host._private(root)
    path = root / "operator.db"
    source.session_host._private(path)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=2)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        yield db


def status(root, ticket):
    with _reader(root) as db:
        return _read_result(db, ticket)


def _report(db, ticket, *, detail=False, suite=None):
    result = _read_result(db, ticket)
    if result["status"] == "missing":
        return result
    scope = result["scope"]
    record = result.get("receipt", {})
    measured = {s["name"]: s for s in record.get("steps", [])}
    steps = []
    for step in scope["steps"]:
        name = step["name"]
        if suite and suite != name:
            continue
        outcome = measured.get(name, {})
        state = "unconfirmed" if not record else "reused" if scope["reuse"] else "not_run"
        item = dict(name=name, state=outcome.get("state", state), durationMs=outcome.get("durationMs"))
        if detail:
            item.update(tool=step.get("tool"), argvSha256=step["argvSha256"],
                        seconds=step["seconds"], memoryMiB=step["memoryMiB"],
                        expected=step["expected"], retries=step.get("retries", 0), attempts=[])
            if outcome and item["state"] != "reused":
                for event in outcome.get("attempts", [outcome]):
                    fields = ("state", "exit", "durationMs", "stdoutBytes", "stderrBytes", "stdoutSha256",
                              "stderrSha256")
                    attempt = {k: event[k] for k in fields if k in event}
                    if attempt.get("exit", 0) < 0:
                        attempt["signal"] = -attempt["exit"]
                    item["attempts"].append(attempt)
        steps.append(item)
    row = dict(ticket=ticket, status=result["status"], task=scope["task"], attempt=scope["attempt"],
               repository=scope["source"]["repository"], head=scope["source"]["head"], full=scope["full"],
               measuredAt=record.get("measuredAt"), verdict=record.get("verdict"), steps=steps,
               evidenceSha256=result.get("evidenceSha256"))
    if detail:
        held, resets = _suite_state(db, scope)
        if "quarantineDays" in scope:
            row.update(quarantineDays=scope["quarantineDays"], recheckAfter=scope["recheckAfter"])
        row.update(held=held, clearedBy=resets, recipeSha256=scope["recipeSha256"],
                   snapshotSha256=scope["snapshotSha256"], artifactSha256=record.get("artifactSha256"),
                   reuse=scope["reuse"], buildReuse=scope.get("buildReuse"))
        if "objectInputs" in scope:
            row.update(objectReuse=scope["objectReuse"], objects=record.get("objects"))
            if "ccacheInputs" in scope:
                row["ccacheHits"] = record.get("ccacheHits")
    return row


def diagnostics(root, ticket):
    """Verified structured results, without commands, filesystem paths or command output."""
    with _reader(root) as db:
        return _report(db, ticket, detail=True)


def history(root, *, before=None, limit=10, suite=None):
    """Page by reservation. A suite filter never widens the indexed read."""
    _require(type(limit) is int and 1 <= limit <= 20 and (suite is None or _id(suite))
             and (before is None or type(before) is int and 1 <= before < 2**63), "invalid_page")
    with _reader(root) as db:
        rows = []
        if _exists(db, "whitewh_runs"):
            rows = db.execute("""SELECT rowid,ticket FROM whitewh_runs WHERE rowid<?
                ORDER BY rowid DESC LIMIT ?""", (before or 2**63 - 1, limit + 1)).fetchall()
        items = [_report(db, r["ticket"], suite=suite) for r in rows[:limit]]
        return dict(items=[item for item in items if item["steps"]],
                    nextBefore=rows[limit - 1]["rowid"] if len(rows) > limit else None)


def recover(host, ticket, *, reviewed=None):
    with host._lock(seconds=source.SETTLE_SECONDS):
        source.require_installation(host)
        result = _read_result(host.db, ticket)
        if reviewed is not None:
            _require(reviewed == result and not result.get("missingNotification"), "changed_notification")
        attempt = result.get("notificationAttempt", 1) - 1
        if reviewed is not None and "receipt" in result and result["status"] in ("unconfirmed", "refused"):
            # Only a separately reviewed delivery may cross this boundary.
            # An unknown request can only look up its original outcome.
            gate = source.gate(host, ticket, measured=True)
            if result["status"] == "refused":
                attempt += 1
            _require(attempt < 4 and all(result["scope"].get(k) == v for k, v in gate.items()),
                     "changed_notification")
            request = _notification(result["request"], attempt)
            _require(not host.db.execute("SELECT 1 FROM control WHERE action='notify' AND request=? LIMIT 1",
                                         (request,)).fetchone(), "changed_notification")
        elif result["status"] != "unknown":
            return result
        _require(result["scope"]["generation"] == host.generation, "stale_generation")
        payload = host.db.execute("SELECT payload FROM whitewh_receipts WHERE ticket=?", (ticket,)).fetchone()[0]
    # An admitted notification enters only Host's outcome lookup. A saved
    # measurement with no admission can offer that exact payload once.
    host.notify(_notification(result["request"], attempt), payload)
    return status(host.root, ticket)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="action", required=True)
    clear = commands.add_parser("clear-build-cache", allow_abbrev=False)
    clear.add_argument("--operator", required=True, type=Path)
    page = commands.add_parser("history", allow_abbrev=False)
    page.add_argument("--operator", required=True, type=Path)
    page.add_argument("--limit", type=int, default=10)
    page.add_argument("--before", type=int)
    page.add_argument("--suite")
    for name in ("plan", "run", "status", "recover", "diagnostics"):
        cmd = commands.add_parser(name, allow_abbrev=False)
        cmd.add_argument("--operator", required=True, type=Path)
        cmd.add_argument("--ticket", required=True)
        if name in ("plan", "run"):
            cmd.add_argument("--repo", required=True, type=Path)
            cmd.add_argument("--head", required=True)
            cmd.add_argument("--recipe", required=True, type=Path)
            cmd.add_argument("--assets", type=Path)
            cmd.add_argument("--file", dest="files", action="append", default=[])
            cmd.add_argument("--fresh", action="store_true")
            policy = cmd.add_mutually_exclusive_group()
            policy.add_argument("--recheck", action="store_true")
            policy.add_argument("--quarantine-days", type=int, metavar="DAYS",
                                help="Require --full and active holds at least DAYS old (1 to 3650)")
            cmd.add_argument("--pool", type=Path)
            cmd.add_argument("--slots", type=int, default=1)
            cmd.add_argument("--wait", type=int, default=0, metavar="SECONDS")
            select = cmd.add_mutually_exclusive_group(required=True)
            select.add_argument("--base")
            select.add_argument("--full", action="store_true")
        if name == "run":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        root = args.operator
        _require(root.resolve(strict=True) == root, "noncanonical_operator")
        if args.action == "history":
            result = history(root, before=args.before, limit=args.limit, suite=args.suite)
        elif args.action == "diagnostics":
            result = diagnostics(root, args.ticket)
        elif args.action == "status":
            result = status(root, args.ticket)
        else:
            with closing(source.ToolHost(root, cli="/usr/bin/false")) as host:
                if args.action == "clear-build-cache":
                    print(json.dumps(clear_build_cache(host)))
                    return 0
                if args.action == "recover":
                    result = recover(host, args.ticket)
                else:
                    job = Job(args.ticket, args.repo, args.head, args.recipe, tuple(args.files),
                              args.base, args.full, args.fresh, args.pool, args.slots, args.wait, args.recheck,
                              args.assets, args.quarantine_days)
                    result = plan(host, job) if args.action == "plan" else run(host, job, args.scope)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError, EOFError,
            source.channel.ProtocolError):
        print('{"error":"runner_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    if args.action in ("history", "diagnostics"):
        return int(result.get("status") == "missing")
    passed = args.action == "plan" or (result["status"] == "applied" and result["receipt"]["verdict"] == "pass")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
