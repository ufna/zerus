# Give a worker one Git branch per task

Use this option when the same worker will handle several tasks in one
private Git worktree. The Linux [source operator](control.md) switches
before it sends **Work** or **Verify**. Leave it off for shared folders.
The desktop's **Separate folder** choice by itself keeps the branch fixed.

## Set up the worker

1. Use [the batch tool](checkouts.md) to create and install a local batch
   with a new worktree per participating worker. Omit the slot's `task`
   field. Leave the Lead and Reviewer out of this policy. They can share
   the source checkout. Keep the approved base branch at its reviewed
   commit for the life of this installation.
2. Before the first session reservation or notification, review the
   following policy from the same kit. Use the private batch record and
   the operator path from the previous step. For a second worker add
   another `--slot` to the array before review.

```bash
branches=examples/whitewh/branches.py
policy=(--operator "$OPERATOR" --batch "$ROOT/.whitewh-feature.batch" --slot 2)
python3 -IB "$branches" plan "${policy[@]}"
```

3. Check the operator generation, session approval, program, expiry,
   base, folder and branch names. Approval covers tasks 1–64 on each
   selected slot for that installation. For example, task 7 on slot 2
   uses `whitewh/feature-slot-2-task-7`. All those names must be free.
   Set `POLICY_SHA` to the reviewed `scopeSha256`.

```bash
python3 -IB "$branches" enable "${policy[@]}" --scope "$POLICY_SHA"
python3 -IB "$branches" status --operator "$OPERATOR"
```

4. [Assign tasks and start the team](control.md#draft-approve-and-run).
   Keep assignments fixed if the task depends on a particular checkout.
   Tell authors to commit their work on the selected branch. Give
   reviewers, testers and the Lead its full name or use the automatic
   commit handoff below. **Review**, **Test** and **Lead** do not
   switch branches. Their sessions can be on a different task's branch.
   Use [measured builds](runner.md) for a pinned commit.

A session starts in its original slot folder. An idle worker switches
branches on its first instruction for each task. New branches start at
the approved base even if the previous task has advanced. Returning to a
task requires the tip recorded when the worker left it. A different worker
has its own namespace. There is no automatic commit, copy, push or branch
deletion. The [shared-file baseline](auto.md#separate-a-shared-task-from-pre-existing-edits)
requires a fixed checkout.

## Pin the commit for review

For code tasks, add `--pin-reviews` to **both** the plan and enable
commands above. For example, before the original plan command run
`policy+=(--pin-reviews)`. Review `pinReviews: true`, the worker slots
and the base in the proposed scope. Only Work on these slots requires
a commit. Keep the assignments fixed or select all possible authors.
No additional confirmation is needed between tasks.

* Ask the author to commit the change before reporting success. Example
  for Work and its checks: "Author commits the fix to sum.c. Expect 42."
  Authorize Git writes only in the dedicated test worktree. Give all
  checkers access to the same objects. The operator does not transfer them.
* On the first verified successful Work receipt the operator records the
  clean task branch tip before releasing the result to the scheduler.
  The agent returns an integer. The commit comes from the operator's
  observation at that point. Keep sole use of the checkout through capture.
* Review, Test, Lead and self-Verify receive the full base and head IDs
  for that attempt. They can inspect `git diff BASE..HEAD` after the author
  moves on to another branch. This identifies the requested version.
  A positive agent verdict alone cannot prove the objects were inspected.
* The task card shows the range. `branches.py status` includes the work
  request, slot, attempt, base, head and guest acknowledgement in
  `commits`. A restart recovers this same record. A lost notification
  gets a new identity only if the previous one was refused and the
  installed program confirms there is no committed decision.
* Use that exact head and repository for [Build](runner.md). Affected
  suites need the approved base. A changed head or working file overlay
  is refused. Keep the measured checkout on that commit through the run.
  A [Land](publication.md) step still needs a free destination ref and a
  direct child or verified two-parent candidate. On correction, prepare
  that history before reporting the new Work result.

**No verified commit** holds the attempt when the checkout is dirty,
history cannot be verified or the tree is unchanged from the base or
an earlier submitted attempt. Inspect the work before authorizing a new
attempt. Checks need room for two full IDs. If the check text exceeds
the program's byte limit, the operator refuses Work before delivery.
Look for `branch_commit_text_limit` in the audit. Shorten the request
or prepare a [plan with details](new-team.md) for a new installation.
After a Work reservation on a pinned slot, use another pinned slot for
any later reassignment of that task. An unpinned successor records
`branch_pin_required` and receives no Work message.
Shared-folder tasks and ordinary branch switching keep their original
behavior without this option.

## Keep sole use of the checkout

Use a trusted repository, current source tools and a dedicated local
session. During operation keep all other writers out of the selected
folders, refs and Git configuration. This includes other coordinators,
background jobs and manual input. The operator checks identity and
readiness before switching. The native session owner checks again before
delivery. Neither provides a continuous lock against outside writers.
A switch admitted before revocation may finish. Closing the grant fences
subsequent admission. Use a new installation to change the policy.

Use clean regular-file trees within the [snapshot limits](workspace.md#limits).
Staged changes, local edits, ignored and untracked files, extra directories,
symlinks, submodules, attribute files and configured filters can block a
switch. Private permissions on checked-out files are supported. Changing
branches can take time because the operator reads the files before and
after a switch. It leaves edits alone during later work on the same task.

## After an interruption

Use `status` above. Each row shows the effect, worker slot, task, old and
new refs and commits and the confirmation time. A confirmed switch does
not prove delivery. Check the [operator audit](control.md) separately.
Each page contains up to 128 switches and 128 commits. When the result
includes `nextAfter`, repeat `status` with `--after` and that number.
An unconfirmed switch on any page makes the status `unknown`.

* **Before Git** — `branch_checkout_not_ready` means the operator did not
  try to switch. Inspect the worktree and preserve unfinished work. Once
  it is clean and the original pins still match, continue the same
  `run` or `watch`. It keeps the original pending session request.
* **After admission** — `inspect_unconfirmed_switch` blocks further sends.
  Inspect the exact record and the worker's files and index. If the
  original target is already selected, clean and at the exact recorded
  commit, confirm that observation with the recorded effect ID.
  This checks Git without writing to it or sending work.

```bash
python3 -IB "$branches" confirm --operator "$OPERATOR" \
  --scope "$POLICY_SHA" --effect work-7-1
```

* **After confirmation** — if a worker was still busy, the first pending
  instruction checks the same clean landing on resumption. A changed
  destination or missing proof requires inspection. Never reset a user's
  work or repeat an uncertain switch. If the evidence cannot be confirmed,
  [revoke](control.md) and keep the checkout and journal for inspection.
