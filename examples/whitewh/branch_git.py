"""Local Git operations for one exclusively held WhiteWh worker checkout.

The caller binds the original batch receipt, authorizes fresh versus returning
refs and records an attempt before switch(). An interrupted switch is never
replayed here. A check of an already selected task leaves its edits alone.
"""

from __future__ import annotations

from functools import wraps
import json
import os
from pathlib import Path
import re
import stat
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    from checkouts import control, integration
    from integration import ReviewError, _require, git, repository, source, tracked, workspace
finally:
    sys.path.pop(0)


def _checked(fn):
    @wraps(fn)
    def checked(*args, **kwargs):
        try:
            return fn(*args, **kwargs)
        except control.Refused as error:
            raise ReviewError(str(error)) from None
        except (OSError, ValueError, RuntimeError, KeyError, TypeError):
            raise ReviewError("invalid_slot_checkout") from None
    return checked


def _regular(path):
    if not workspace._exists(path):
        return False
    info = path.lstat()
    _require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "unsafe_git_file")
    return True


def _direct_path(root, name):
    path = root / name
    parent = root
    for part in Path(name).parts[:-1]:
        parent = parent / part
        if workspace._exists(parent):
            _require(stat.S_ISDIR(parent.lstat().st_mode), "unsafe_git_directory")
    _require(not workspace._exists(path.with_name(path.name + ".lock")), "git_operation_in_progress")
    return _regular(path)


def _tip(folder, common, ref):
    # A dangling symref is absent from for-each-ref. It is never a free name.
    present = _direct_path(common, ref)
    _direct_path(common, "logs/" + ref)
    row = git(folder, "for-each-ref", "--count=1", "--format=%(refname)", "--", ref)
    if not row:
        _require(not present, "invalid_ref")
        return None
    return tracked(folder, ref)


def _registrations(folder, common):
    linked = common / "worktrees"
    _require(stat.S_ISDIR(linked.lstat().st_mode), "invalid_git_directory")
    roots = [common]
    with os.scandir(linked) as children:
        for item in children:
            _require(len(roots) < 1024 and item.is_dir(follow_symlinks=False), "invalid_git_directory")
            roots.append(Path(item.path))
    # A detached checkout can still own the destination during bisect or rebase.
    for root in roots:
        _require(_regular(root / "HEAD") and (root == common or _regular(root / "gitdir")),
                 "incomplete_registration")
        for name in ("rebase-apply", "rebase-merge", "BISECT_START", "MERGE_HEAD", "CHERRY_PICK_HEAD",
                     "REVERT_HEAD", "sequencer", "HEAD.lock"):
            _require(not workspace._exists(root / name), "git_operation_in_progress")
    # Git silently skips some incomplete registrations. A missing row could
    # otherwise make a branch owned by a different checkout look available.
    rows = git(folder, "worktree", "list", "--porcelain", "-z", limit=1 << 20).split(b"\0")
    listed = [row for row in rows if row.startswith(b"worktree ")]
    _require(len(listed) == len(set(listed)) == len(roots), "incomplete_registration")
    return rows


def _state(folder, home_ref, base_ref, base_head, allowed):
    _require(sys.platform == "linux" and isinstance(folder, Path), "linux_slot_required")
    _require(re.fullmatch(r"refs/heads/[A-Za-z0-9._/-]{1,244}", base_ref)
             and not any(part in ("", ".", "..") for part in base_ref.split("/"))
             and re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", base_head), "invalid_base")
    _require(re.fullmatch(r"refs/heads/whitewh/[a-z][a-z0-9-]{0,23}-slot-(?:[2-9]|1[0-5])", home_ref)
             and folder.name == home_ref.rsplit("/", 1)[1], "invalid_worker_home")
    _require(type(allowed) is list and len(allowed) <= 64
             and all(re.fullmatch(re.escape(home_ref) + r"-task-(?:[1-9]|[1-5][0-9]|6[0-4])", ref)
                     for ref in allowed) and len(allowed) == len(set(allowed))
             and base_ref not in (home_ref, *allowed), "invalid_task_branches")
    control.private(folder)
    _require(_regular(folder / ".git"), "linked_checkout_required")
    admin = workspace._checkout(folder)
    common, repo_id = repository(folder)
    parent = integration._parent(folder.parent, folder)
    marker = control.read(folder.parent / (".whitewh-" + folder.name), control.LIMIT)
    record = json.loads(marker)
    scope = record["scope"]
    _require(marker == control.encode(integration.approval(scope)) and scope["parent"] == parent
             and scope["path"] == str(folder) and scope["branch"] == home_ref and scope["base"] == base_ref
             and scope["source"]["head"] == base_head and scope["source"]["repository"] == repo_id,
             "changed_area_record")
    dot = Path(os.fsdecode(git(folder, "rev-parse", "--absolute-git-dir")[:-1]))
    _require(dot.parent == common / "worktrees" and integration.identity_of(dot, dot.stat()) == admin,
             "changed_admin")
    rows = _registrations(folder, common)
    _require(not workspace._exists(dot / "locked") and _direct_path(dot, "index"), "invalid_worker_index")
    _direct_path(dot, "logs/HEAD")
    _direct_path(common, "packed-refs")
    _require(_tip(folder, common, base_ref) == base_head, "changed_base")
    home_head = _tip(folder, common, home_ref)
    _require(home_head, "missing_worker_home")
    # All task names are siblings of the validated home ref. A dangling
    # loose symref can be hidden even from a full for-each-ref listing.
    for ref in allowed:
        loose = common / ref
        if _regular(loose):
            _require(re.fullmatch(rb"[0-9a-f]{%d}\n?" % len(base_head), source._read(loose, 128)),
                     "invalid_task_ref")
    current = git(folder, "symbolic-ref", "--no-recurse", "HEAD").decode("ascii").removesuffix("\n")
    _require(current in (home_ref, *allowed), "unexpected_branch")
    head = home_head if current == home_ref else _tip(folder, common, current)
    _require(head, "missing_task_branch")
    name = b"worktree " + os.fsencode(folder)
    _require(rows.count(name) == 1, "wrong_registration")
    i = rows.index(name)
    _require(rows[i + 1:i + 3] == [b"HEAD " + head.encode(), b"branch " + current.encode()]
             and all(rows.count(b"branch " + ref.encode()) == int(ref == current)
                     for ref in (home_ref, *allowed)), "branch_checked_out")
    info = folder.stat()
    pin = dict(directory=[info.st_dev, info.st_ino], admin=admin, repository=repo_id,
               areaSha256=control.digest(marker), areaScopeSha256=record["scopeSha256"], allowed=sorted(allowed))
    return pin, current, head, common


@_checked
def inspect_slot(folder: Path, *, home_ref: str, base_ref: str, base_head: str, allowed: list[str]) -> dict:
    """Return policy and checkout pins stable across authorized commits and switches."""
    return _state(folder, home_ref, base_ref, base_head, allowed)[0]


def _entries(folder, head, current):
    _, entries = source.manifest(folder, head, require_head=current)
    workspace._paths(entries)
    _require(all(part.casefold() not in (".gitattributes", ".gitmodules")
                 for name, *_ in entries for part in name.split("/")), "unsupported_attributes")
    return entries


def _safe_config(folder, common):
    keys = git(folder, "config", "--local", "--no-includes", "--name-only", "--list", "-z")
    _require(not any(key.startswith((b"filter.", b"core.attributesfile", b"extensions.refstorage"))
                     for key in keys.lower().split(b"\0"))
             and not workspace._exists(common / "info" / "attributes"), "unsupported_attributes")
    integration.check_update_hooks(folder)


def _clean(folder, entries):
    # Compare raw index entries and every working file, including ignored paths.
    # Git may write 0600/0700 under the operator's private umask. Keep checking
    # owner permissions, executable bits, extra writes, special bits and links.
    index = b"".join(b"H 100%o " % mode + oid + b" 0\t" + name.encode() + b"\0"
                     for name, mode, oid, _ in entries)
    _require(git(folder, "ls-files", "--stage", "-v", "-z", limit=len(index)) == index, "changed_index")
    files = {folder / name: (mode, oid, length) for name, mode, oid, length in entries}
    directories = set()
    for file in files:
        for parent in file.parents:
            if parent == folder or parent in directories:
                break
            directories.add(parent)

    def visit(path):
        with os.scandir(path) as items:
            for item in items:
                child = Path(item.path)
                if child == folder / ".git":
                    continue
                if child in directories:
                    _require(item.is_dir(follow_symlinks=False), "changed_folder")
                    directories.remove(child)
                    visit(child)
                    continue
                _require(child in files, "unexpected_file")
                mode, oid, size = files.pop(child)
                pin = item.stat(follow_symlinks=False)
                actual = stat.S_IMODE(pin.st_mode)
                _require(stat.S_ISREG(pin.st_mode) and actual & 0o700 == mode & 0o700
                         and not actual & ~mode, "changed_file")
                source.verify_blob(source._read(child, size, pin), oid, size)

    visit(folder)
    _require(not files and not directories, "missing_file")


@_checked
def check_ready(folder: Path, *, pin: dict, home_ref: str, base_ref: str, base_head: str,
                allowed: list[str], target: str) -> dict:
    """Preflight a transition without creating a ref, refreshing the index or running hooks."""
    actual, current, head, common = _state(folder, home_ref, base_ref, base_head, allowed)
    _require(control.encode(actual) == control.encode(pin), "changed_slot")
    _require(target in (home_ref, *allowed), "invalid_destination")
    if target == current:
        return dict(current=current, head=head, destination=head)
    destination = _tip(folder, common, target)
    _require(destination or target != home_ref, "missing_worker_home")
    _safe_config(folder, common)
    before = _entries(folder, head, True)
    if (destination or base_head) != head:
        _entries(folder, destination or base_head, False)
    _clean(folder, before)
    return dict(current=current, head=head, destination=destination)


@_checked
def verify_landing(folder: Path, *, pin: dict, home_ref: str, base_ref: str, base_head: str,
                   allowed: list[str], target: str, head: str) -> dict:
    """Verify the exact clean destination after a lost reply. Never run another switch."""
    actual, branch, tip, common = _state(folder, home_ref, base_ref, base_head, allowed)
    _require(control.encode(actual) == control.encode(pin) and branch == target and tip == head,
             "unconfirmed_switch")
    _safe_config(folder, common)
    _clean(folder, _entries(folder, head, True))
    return dict(branch=target, head=head)


@_checked
def review_commit(folder: Path, *, pin: dict, home_ref: str, base_ref: str, base_head: str,
                  allowed: list[str], target: str) -> str:
    """Return the exact clean task tip for review without refreshing the index or switching."""
    state = _state(folder, home_ref, base_ref, base_head, allowed)
    actual, branch, head, common = state
    _require(control.encode(actual) == control.encode(pin), "changed_slot")
    _require(target in allowed and branch == target, "wrong_task_branch")
    _require(head != base_head, "missing_task_commit")
    _safe_config(folder, common)
    _clean(folder, _entries(folder, head, True))
    # The checkout check rejects shallow history, grafts and replacements.
    # Require Git to follow the actual commit objects even with a cached graph.
    try:
        git(folder, "-c", "core.commitGraph=false", "merge-base", "--is-ancestor", base_head, head, limit=0)
    except ReviewError:
        raise ReviewError("unverified_task_ancestry") from None
    _require(_state(folder, home_ref, base_ref, base_head, allowed) == state, "changed_task_commit")
    return head


@_checked
def switch(folder: Path, *, pin: dict, home_ref: str, base_ref: str, base_head: str,
           allowed: list[str], target: str, expected: dict | None = None) -> dict:
    """Run one non-forced Git switch. The caller must fence any uncertain outcome."""
    ready = check_ready(folder, pin=pin, home_ref=home_ref, base_ref=base_ref, base_head=base_head,
                        allowed=allowed, target=target)
    _require(expected is None or ready == expected, "changed_transition")
    head = ready["destination"] or base_head
    if target != ready["current"]:
        short = target.removeprefix("refs/heads/")
        args = [short] if ready["destination"] else ["--no-track", "-c", short, base_head]
        git(folder, "-c", "core.autocrlf=false", "-c", "core.filemode=true", "-c", "core.ignorecase=false",
            "switch", "--no-guess", "--no-recurse-submodules", "--no-overwrite-ignore", *args, timeout=30)
        return verify_landing(folder, pin=pin, home_ref=home_ref, base_ref=base_ref, base_head=base_head,
                              allowed=allowed, target=target, head=head)
    return dict(branch=target, head=head)
