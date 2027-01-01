# Choose Git working folders for WhiteWh members

Use [checkouts.py](checkouts.py) with the private Linux [source operator](control.md).
One review covers local Git changes. A second review covers the session grant.
By default every slot gets its own fresh branch, checkout and index at the
same commit. You can place selected slots in an existing checkout instead.
All checkouts share Git objects and refs. Separate working directories
provide no access control between agents.

## Plan the local batch

Use the reviewed kit, Python 3.11+ and Git at `/usr/bin/git`. Follow
[Prepare a review](control.md#prepare-a-review) for the operator requirements,
local machine ID, CLI, project and expiry. Use absolute paths without symlinks.
Keep exclusive control of the trusted repository, Git configuration and paths
through installation. Stop other writers and Git maintenance first.

In Bash from the kit root, set `REPO` to an existing checkout root. Choose a
local branch and independently verify its full lowercase commit ID. Create a
new private directory outside all repositories. Leave the config and operator
paths absent.

```bash
umask 077
PRIVATE_FOLDER="$HOME/whitewh-feature"
ROOT="$PRIVATE_FOLDER/worktrees"
mkdir -m 700 -- "$PRIVATE_FOLDER" "$ROOT"
SPEC="$PRIVATE_FOLDER/batch.json"
CONFIG="$PRIVATE_FOLDER/config.json"
OPERATOR="$PRIVATE_FOLDER/team"
batch=examples/whitewh/checkouts.py
tool=examples/whitewh/control.py
paths=(--spec "$SPEC" --config "$CONFIG" --operator "$OPERATOR")
git -C "$REPO" rev-parse --verify refs/heads/main
```

Save this UTF-8 JSON privately in `$SPEC` (0600, unique keys, at most
128 KiB). Replace the paths, UUIDs, commit and expiry. The sample expiry
intentionally refuses setup. The three sibling paths in `paths` must stay
outside the worktree root. Keep the spec unchanged, including whitespace.

```json
{
  "repo": "/absolute/source",
  "base": "refs/heads/main",
  "head": "0123456789abcdef0123456789abcdef01234567",
  "root": "/absolute/whitewh-feature/worktrees",
  "batch": "feature",
  "machine": "790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715",
  "project": "d1517168-af1d-4c84-b49b-61d543471f23",
  "program": "/absolute/kit/examples/whitewh/whitewh.py",
  "cli": "/absolute/path/to/hgs",
  "expires": 0,
  "limit": 32,
  "slots": [
    {"agent": "codex"},
    {"agent": "codex", "task": 1},
    {"agent": "claude", "task": 2},
    {"agent": "codex"}
  ]
}
```

* Choose a new batch name of 1–24 lowercase ASCII letters, digits or hyphens,
  starting with a letter. Allow space for a full copy per new worktree. The
  [source limits](workspace.md#limits) apply to the pinned commit. Only
  raw tracked regular files are copied. Source edits and staging stay intact.
* Use four slots with the stock file or 3–16 with a [generated program](roster.md).
  Order them Lead, workers, Reviewer. Use one local owner and fresh sessions.
  Each slot requires `agent` and may pin `model` and `account`. With
  both set, a slot can also pin [effort](control.md). A worker in a
  new worktree can name one distinct `task` number (1–64) to label its branch.
* Set a future Unix expiry within 24 hours and a limit of 1–128 starts
  and sends combined for the stock program. A [matching generated
  program](quota.md) supports 129–1,024. Optional `per_hour` may further
  restrict that limit.

## Choose placement

Use the optional `placement` field per slot. For example, replace the
`slots` list above to share the source checkout between the Lead and
Reviewer and prepare two private worktrees for the workers.

```json
[
  {"agent": "codex", "placement": "shared"},
  {"agent": "codex", "placement": "worktree", "task": 1},
  {"agent": "claude", "task": 2},
  {"agent": "codex", "placement": "read_only"}
]
```

| Placement | Folder and branch |
| --- | --- |
| `worktree` or omitted | Create a new slot folder and branch from `base` at `head`. An all-worktree batch allows the source checkout to be on another branch. |
| `shared` | Use `repo` directly on its existing `base` branch at `head`. Omit `task`. |
| `read_only` | Use the same existing folder and branch as `shared`. Omit `task`. This label states the intended role for review. |

**`read_only` is advisory only.** Both existing-folder placements grant
the same access. Each session may see and modify staged, unstaged,
untracked, ignored and future data in this checkout. Only use these
placements if that exposure is acceptable. The label stays in the batch
review. It does not sandbox a session, enforce a role or change its prompt.
Review task routing and give explicit instructions for read-only work.

If any slot uses the existing checkout, `repo` must already be on the
exact local branch named by `base`, checked out there alone. A detached
HEAD or another branch at the same commit fails review. The base pin
identifies committed data. It gives no guarantee about working files or
the index. The tool leaves them in place without scanning them. Keep
the program and CLI outside this checkout. Even a batch with only shared
slots needs the private `root` for the two review records.

## Review and create

```bash
python3 -IB "$batch" plan "${paths[@]}"
```

Planning is read-only. Check `scope.source`, the base, every branch in
`scope.areas`, every launch folder in `scope.settings.targets`, program and
CLI digests, identities, paths and budgets. When sharing, check the
placement of every slot and the directory identity and access warning
in `scope.shared`. For slot 2 here, expect
`$ROOT/feature-slot-2-task-1` on `refs/heads/whitewh/feature-slot-2-task-1`.
Set `BATCH_SHA` to the approved `scopeSha256`. Creation reserves the whole
batch before the first [worktree addition](operator.md#separate-work-areas).
It contacts no session owner.

```bash
python3 -IB "$batch" create "${paths[@]}" --scope "$BATCH_SHA"
python3 -IB "$batch" status "${paths[@]}"
```

## Review the generated grant

Require `status=ready`. The new private config includes each directory's
device and inode. Both `shared` and `read_only` resolve to the same folder
and identity in this grant. Review it and the exact installation proposal in private.

```bash
python3 -IB "$tool" plan --operator "$OPERATOR" --config "$CONFIG"
```

Verify every ordered slot, folder, executable, permission and expiry.
Set `CONTROL_SHA` to this proposal's independently approved `scopeSha256`.
It must match `controlScopeSha256` from the ready batch. Use the wrapper
below for installation. It first rechecks the batch records, base, branches
and checkout identities. It checks index entries and file contents only
in the new worktrees. A direct `control.py install` skips those extra
checks. Installation contacts the local owner
and persists a real grant. It starts no sessions.

```bash
python3 -IB "$batch" install "${paths[@]}" --scope "$CONTROL_SHA"
python3 -IB "$tool" status --operator "$OPERATOR"
```

## Assign the work and review the result

For [one branch per task](branches.md), use a fresh worker without the
`task` label. Enable the switching policy immediately after installation.
The rest of this section describes fixed branches.

Follow [Draft, approve and run](control.md#draft-approve-and-run). The task
number in a branch name creates no task or assignment. For draft task 1
in this example use **Open task** (`open`, `1`), **Assign work** (`assign`,
`2`) and **Change pipeline** (`pipeline`, `code`). Use a fresh view offer
for each command. Check all routes before approval. Keep the same worker
for corrections and dedicate that slot to this task.

Include the branch in the instruction, for example `Fix parser. Worker commits
on whitewh/feature-slot-2-task-1. Checks inspect that commit.` Uncommitted
changes stay in the folder where the worker made them. Give reviewers the
exact commit and verify the diff from the reviewed base. With the default
policy the operator leaves branches in place. The owner pins the launch
directory. Branches and contents can change after the installation check.
Review them again before dispatch, retry, reassignment, testing or landing.
For an external build gate, use a workflow with Build and the
[runner](runner.md) on the reviewed worker commit. The `code` pipeline uses
an agent for Test.

## Interrupted operations

* Before installation, use `checkouts.py status` with the original paths.
  `missing` means there is no batch reservation. `unconfirmed`, changed
  inputs or `inspect_batch_no_retry` require manual inspection. Keep every
  `.whitewh-*` record, config, worktree and branch. Never replay an
  uncertain creation or install from a partial config.
* Once the operator path exists, use [control status and enrollment
  recovery](control.md#install-after-review) on that exact operator.
  Preserve the original grant and check the actual folders again before
  continuing. There is no automatic rollback, removal or branch reuse.
