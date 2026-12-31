# Prepare a Git worktree for each WhiteWh member

Use [checkouts.py](checkouts.py) with the private Linux [source operator](control.md).
One review covers local Git changes. A second review covers the session grant.
Every slot gets its own fresh branch, checkout and index at the same commit.
The checkouts share Git objects and refs. Separate working directories provide
no access control between agents.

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
  starting with a letter. Allow space for a full copy per member. The
  [source limits](workspace.md#limits) apply to the pinned commit. Only
  raw tracked regular files are copied. Source edits and staging stay intact.
* Use four slots with the stock file or 3–16 with a [generated program](roster.md).
  Order them Lead, workers, Reviewer. Use one local owner and fresh sessions.
  Each slot requires `agent` and may pin `model` and `account`. A worker can
  name one distinct `task` number (1–64). This labels its branch for review.
* Set a future Unix expiry within 24 hours and a limit of 1–128 starts
  and sends combined. Optional `per_hour` may further restrict that limit.

```bash
python3 -IB "$batch" plan "${paths[@]}"
```

Planning is read-only. Check `scope.source`, the base, every branch in
`scope.areas`, every launch folder in `scope.settings.targets`, program and
CLI digests, identities, paths and budgets. For slot 2 here, expect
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
device and inode. Review it and the exact installation proposal in private.

```bash
python3 -IB "$tool" plan --operator "$OPERATOR" --config "$CONFIG"
```

Verify every ordered slot, folder, executable, permission and expiry.
Set `CONTROL_SHA` to this proposal's independently approved `scopeSha256`.
It must match `controlScopeSha256` from the ready batch. Use the wrapper
below for installation. It first rechecks the batch records, base,
branches, worktrees, index entries and file contents. A direct `control.py
install` skips those extra checks. Installation contacts the local owner
and persists a real grant. It starts no sessions.

```bash
python3 -IB "$batch" install "${paths[@]}" --scope "$CONTROL_SHA"
python3 -IB "$tool" status --operator "$OPERATOR"
```

## Assign the work and review the result

Follow [Draft, approve and run](control.md#draft-approve-and-run). The task
number in a branch name creates no task or assignment. For draft task 1
in this example use **Open task** (`open`, `1`), **Assign work** (`assign`,
`2`) and **Change pipeline** (`pipeline`, `code`). Use a fresh view offer
for each command. Check all routes before approval. Keep the same worker
for corrections and dedicate that slot to this task.

Include the branch in the instruction, for example `Fix parser. Worker commits
on whitewh/feature-slot-2-task-1. Checks inspect that commit.` Other slots
cannot see uncommitted changes in their own checkout. Give reviewers the
exact commit and verify the diff from the reviewed base. The scheduler
does not switch branches or transport changes. The owner pins the launch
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
