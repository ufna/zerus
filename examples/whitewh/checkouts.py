"""Review local WhiteWh slot folders, prepare new worktrees, then review installation separately."""

import json
import os
from pathlib import Path
import re
import stat
import sys

if __name__ == "__main__" and sys.platform != "linux":
    print('{"error":"linux_required"}', file=sys.stderr)
    raise SystemExit(2)

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import integration
    from control import canonical, digest, encode, require
    from integration import git, identity_of, repository, source, workspace
finally:
    sys.path.pop(0)


SHARED_NOTICE = (
    "Shared and read_only slots use the existing checkout. Staged, unstaged, untracked, ignored "
    "and future data may be visible and mutable. The base pin does not guarantee working contents. "
    "read_only is advisory only. No write protection is applied."
)


def save(path, data, parent):
    """Create one durable, private record. Never replace or delete an uncertain write."""
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        require(identity_of(path.parent, os.fstat(directory)) == parent, "changed_parent")
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with os.fdopen(os.open(path.name, flags, 0o600, dir_fd=directory), "wb") as stream:
            stream.write(encode(data))
            stream.flush()
            os.fsync(stream.fileno())
        os.fsync(directory)
    finally:
        os.close(directory)


def checkout(path, repo_id, branch, head, *, existing=False):
    if not existing:
        control.private(path)
    admin = workspace._checkout(path)
    info = path.stat()
    require(repository(path)[1] == repo_id and integration.tracked(path, branch) == head
            and git(path, "symbolic-ref", "--no-recurse", "HEAD") == branch.encode() + b"\n", "changed_checkout")
    return dict(directory=[info.st_dev, info.st_ino], admin=admin)


def clean(path, entries):
    """Compare the fresh index and files without invoking checkout filters or touching the index."""
    index = b"".join(b"H 100%o " % mode + oid + b" 0\t" + name.encode() + b"\0"
                     for name, mode, oid, _ in entries)
    require(git(path, "ls-files", "--stage", "-v", "-z", limit=len(index)) == index, "changed_index")
    files = {path / name: (mode, oid, length) for name, mode, oid, length in entries}
    folders = set()
    for file in files:
        parent = file.parent
        while parent != path and parent not in folders:
            folders.add(parent)
            parent = parent.parent

    def visit(folder):
        with os.scandir(folder) as children:
            for entry in children:
                file = Path(entry.path)
                if file == path / ".git":
                    continue
                if file in folders:
                    require(entry.is_dir(follow_symlinks=False), "changed_folder")
                    folders.remove(file)
                    visit(file)
                else:
                    require(file in files, "unexpected_file")
                    mode, oid, size = files.pop(file)
                    pin = entry.stat(follow_symlinks=False)
                    require(stat.S_ISREG(pin.st_mode) and stat.S_IMODE(pin.st_mode) == mode,
                            "changed_file")
                    source.verify_blob(source._read(file, size, pin), oid, size)

    visit(path)
    require(not files and not folders, "missing_file")


class Batch:
    def __init__(self, args):
        self.args = args
        self.operator = canonical(args.operator, new=True)
        path = canonical(args.spec)
        new = args.action in ("plan", "create") or not os.path.lexists(args.config)
        self.config = canonical(args.config, new=new)
        control.private(path.parent)
        control.outside_checkout(path)
        require(self.operator.parent == self.config.parent == path.parent
                and len({self.operator, self.config, path}) == 3
                and ".git" not in (self.config.name, self.operator.name), "need_private_siblings")
        self.storage = identity_of(path.parent, path.parent.stat())
        raw = control.read(path, control.LIMIT)
        self.spec_sha = digest(raw)
        spec = json.loads(raw.decode("utf-8"), object_pairs_hook=control.unique)
        fields = {"repo", "root", "base", "head", "batch", "machine", "slots",
                  "cli", "program", "project", "expires", "limit"}
        require(type(spec) is dict and set(spec) - {"per_hour"} == fields, "invalid_spec")
        self.repo, self.root = canonical(spec.pop("repo")), canonical(spec.pop("root"))
        control.outside_checkout(self.root / ".batch")
        self.base, self.head = spec.pop("base"), spec.pop("head")
        self.name, self.machine, self.slots = spec.pop("batch"), spec.pop("machine"), spec.pop("slots")
        require(re.fullmatch("[a-z][a-z0-9-]{0,23}", self.name) and type(self.slots) is list
                and 3 <= len(self.slots) <= 16, "invalid_batch")
        for slot in self.slots:
            require(type(slot) is dict and set(slot) <= {"agent", "model", "effort", "account", "task", "placement"},
                    "invalid_slot")
            placement = slot.setdefault("placement", "worktree")
            require(placement in ("worktree", "shared", "read_only"), "invalid_slot")
            require(placement == "worktree" or "task" not in slot, "invalid_worker_task")
        self.shared = any(s["placement"] != "worktree" for s in self.slots)
        self.record = self.root / (".whitewh-" + self.name + ".batch")
        self.ready = self.root / (".whitewh-" + self.name + ".ready")
        self.settings = spec
        require(all(not file.is_relative_to(self.root) for file in
                    (path, self.repo, Path(spec["cli"]), Path(spec["program"]))), "overlapping_paths")

    def catalog(self):
        return git(self.repo, "worktree", "list", "--porcelain", "-z", limit=1 << 20).split(b"\0")

    def shared_pin(self, info, admin, catalog):
        # Pin the selected checkout and the exact local branch. Do not enumerate the user's files.
        folder, branch = b"worktree " + os.fsencode(self.repo), b"branch " + self.base.encode()
        require(catalog.count(folder) == catalog.count(branch) == 1, "need_shared_base")
        index = catalog.index(folder)
        require(catalog[index + 1:index + 3] == [b"HEAD " + self.head.encode(), branch], "need_shared_base")
        pin = checkout(self.repo, info["repository"], self.base, self.head, existing=True)
        require(pin["admin"] == admin and identity_of(self.repo, self.repo.stat()) == info["checkout"],
                "changed_checkout")
        return pin

    def review(self, *, created=False):
        root, repo = self.root, self.repo
        if not created:
            require(not any(workspace._exists(p) for p in (self.record, self.ready)), "batch_reserved")
        admin = workspace._checkout(repo)
        parent = integration._parent(root, repo)
        require(integration.tracked(repo, self.base) == self.head, "changed_base")
        info, entries = source.manifest(repo, self.head, require_head=self.shared)
        catalog = self.catalog()
        common, _ = repository(repo)
        if not created and any(s["placement"] == "worktree" for s in self.slots):
            namespace = "refs/heads/whitewh"
            require(git(repo, "for-each-ref", "--count=1", "--format=%(refname)", "--", namespace)
                    != namespace.encode() + b"\n", "occupied_area")
        program = canonical(self.settings["program"])
        if program != control.BASE:
            control.private(program.parent)
            control.outside_checkout(program)
        code = control.read(program, control.MAX_SIZE, public=program == control.BASE)
        require(control.recognized(code) and len(self.slots) ==
                int(re.search(rb'"targets":"([0-9]+)"', code[:256])[1]), "wrong_program_or_count")
        extra = {}
        if self.shared:
            require(repo not in program.parents and repo not in Path(self.settings["cli"]).parents, "unsafe_folder")
            extra["shared"] = dict(pin=self.shared_pin(info, admin, catalog), notice=SHARED_NOTICE)
        areas, targets, tasks = [], [], set()
        for number, slot in enumerate(self.slots, 1):
            launch = dict(slot)
            placement = launch.pop("placement")
            if placement != "worktree":
                targets.append(dict(machine=self.machine, slots=[dict(launch, folder=str(repo))]))
                areas.append(dict(slot=number, placement=placement, branch=self.base))
                continue
            key = f"{self.name}-slot-{number}"
            if "task" in launch:
                task = launch.pop("task")
                require(1 < number < len(self.slots) and type(task) is int and 1 <= task <= 64
                        and task not in tasks, "invalid_worker_task")
                tasks.add(task)
                key += f"-task-{task}"
            folder, branch = root / key, "refs/heads/whitewh/" + key
            marker = root / (".whitewh-" + key)
            offer = integration.approval(dict(source=info, admin=admin, base=self.base, branch=branch,
                                              parent=parent, path=str(folder)))
            require(catalog.count(b"worktree " + os.fsencode(folder)) == int(created)
                    and catalog.count(b"branch " + branch.encode()) == int(created), "occupied_area")
            if created:
                require(control.read(marker, control.LIMIT) == encode(offer), "changed_area_record")
            else:
                require(not workspace._exists(marker) and not workspace._exists(common / branch), "occupied_area")
                require(integration.area(repo, self.base, root, key) == offer, "changed_area")
            targets.append(dict(machine=self.machine, slots=[dict(launch, folder=str(folder))]))
            areas.append(dict(slot=number, task=slot.get("task"), branch=branch, scopeSha256=offer["scopeSha256"]))
            if self.shared:
                areas[-1]["placement"] = placement
        config = dict(self.settings, targets=targets)
        grant = {k: v for k, v in config.items() if k not in ("program", "cli")}
        control.session_host._scope(dict(grant, package=control.PAGE["provider"], sha256=digest(code)))
        require(grant.get("per_hour", 1) <= grant["limit"] <= 128, "invalid_budget")
        approval = integration.approval(dict(api=1, repo=str(repo), root=str(root), parent=parent,
            admin=admin, base=self.base, source=info, specSha256=self.spec_sha, storage=self.storage,
            operator=str(self.operator), config=str(self.config), areas=areas, settings=config,
            cliSha256=control.executable(config["cli"]), programSha256=digest(code), **extra))
        require(len(encode(approval)) <= control.LIMIT - 4096, "oversize_batch")
        return approval, entries

    def pins(self, area, repo_id):
        return checkout(self.root / area["branch"].split("/")[-1], repo_id, area["branch"], self.head)

    def verify(self, approval, entries, pins):
        scope = approval["scope"]
        require(control.read(self.record, control.LIMIT) == encode(approval), "changed_batch_record")
        config = dict(self.settings, targets=[])
        for area, target in zip(scope["areas"], scope["settings"]["targets"], strict=True):
            slot = target["slots"][0]
            fresh = area.get("placement", "worktree") == "worktree"
            pin = self.pins(area, scope["source"]["repository"]) if fresh else scope["shared"]["pin"]
            require(pin == pins[area["slot"] - 1], "changed_checkout")
            if fresh:
                clean(Path(slot["folder"]), entries)
            slot = dict(slot, expected_directory=pin["directory"])
            config["targets"].append(dict(machine=self.machine, slots=[slot]))
        if self.shared:
            require(self.shared_pin(scope["source"], scope["admin"], self.catalog()) == scope["shared"]["pin"],
                    "changed_checkout")
        require(integration.tracked(self.repo, self.base) == self.head, "changed_base")
        return config

    def create(self, approval):
        require(approval["scopeSha256"] == self.args.scope, "different_proposal")
        scope, pins = approval["scope"], []
        save(self.record, approval, scope["parent"])
        try:
            for area in scope["areas"]:
                if area.get("placement", "worktree") != "worktree":
                    pins.append(scope["shared"]["pin"])
                    continue
                key = area["branch"].split("/")[-1]
                integration.area(self.repo, self.base, self.root, key, create=area["scopeSha256"])
                pins.append(self.pins(area, scope["source"]["repository"]))
            current, entries = Batch(self.args).review(created=True)
            require(current == approval, "changed_batch")
            config = self.verify(approval, entries, pins)
            save(self.config, config, self.storage)
            receipt = self.receipt(config, pins, scope)
            save(self.ready, receipt, scope["parent"])
        except Exception as error:
            raise control.Refused("inspect_batch_no_retry") from error
        return dict(status="ready", controlScopeSha256=receipt["controlScopeSha256"])

    def receipt(self, config, pins, scope):
        require(control.read(self.config, control.LIMIT) == encode(config), "changed_config")
        grant, review = control.proposal(self.operator, str(self.config))
        expected = {k: v for k, v in config.items() if k not in ("program", "cli")}
        expected.update(package=control.PAGE["provider"], sha256=scope["programSha256"])
        require(grant["cliSha256"] == scope["cliSha256"] and grant["cli"] == config["cli"]
                and grant["program"] == config["program"] and grant["review"] == expected, "changed_control_plan")
        return dict(pins=pins, controlScopeSha256=review["scopeSha256"])

    def status(self):
        if not workspace._exists(self.record):
            require(not workspace._exists(self.ready), "missing_batch_record")
            return dict(status="missing")
        if not workspace._exists(self.ready):
            return dict(status="unconfirmed")
        approval, entries = self.review(created=True)
        raw = control.read(self.ready, control.LIMIT)
        pins = json.loads(raw)["pins"]
        require(type(pins) is list and len(pins) == len(self.slots), "invalid_pins")
        config = self.verify(approval, entries, pins)
        receipt = self.receipt(config, pins, approval["scope"])
        require(raw == encode(receipt), "changed_receipt")
        return dict(status="ready", controlScopeSha256=receipt["controlScopeSha256"])


def execute(args):
    require(sys.platform == "linux", "linux_required")
    batch = Batch(args)
    if args.action == "plan":
        return batch.review()[0]
    if args.action == "create":
        return batch.create(batch.review()[0])
    state = batch.status()
    if args.action == "status":
        return state
    require(args.action == "install" and state["status"] == "ready" and state["controlScopeSha256"] == args.scope,
            "not_approved")
    return control.execute(control.parse(["install", "--operator", args.operator,
                                          "--config", args.config, "--scope", args.scope]))


def main(argv=None):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "create", "status", "install"):
        command = commands.add_parser(name, allow_abbrev=False)
        for option in ("spec", "operator", "config"):
            command.add_argument("--" + option, required=True)
        if name in ("create", "install"):
            command.add_argument("--scope", required=True)
    try:
        print(encode(execute(parser.parse_args(argv))).decode("ascii"))
        return 0
    except Exception as error:
        code = str(error) if isinstance(error, (control.Refused, integration.ReviewError)) else "check_inputs"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
