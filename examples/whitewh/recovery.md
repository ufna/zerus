# Replace a worker after delivery

Use the Linux [source operator](control.md) when a worker has received
**Work** but can no longer report. Closing its reply ticket retires that
session handle for this installation. The original task and attempt stay
in history. No operation is refunded.

**Inspect the original session first.** A slow response, idle terminal or
permission prompt does not establish a crash. Closing a reply ticket
cannot stop a worker, undo its work or recall a message. If the original
could still change the same files or perform the same external action,
keep the task held until you have reconciled its effects.

## Close one reply

1. Stop the foreground watcher. Keep the installation active. Check
   `control.py audit` for the specific send, for example `work-1-1` for
   task 1, attempt 1. Its delivery must be `submitted`, its state
   `confirmed` and its result empty. An unknown delivery cannot use this
   procedure. For a live worker waiting on a condition, use a
   [task wait](README.md#let-a-member-work-on-something-else) instead.
2. Read the local proposal in a private terminal. Check the full text,
   session, machine, slot, launch, run, task and attempt. This command
   contacts no worker.

```bash
tool=examples/whitewh/recovery.py
job=(--operator "$OPERATOR" --effect work-1-1)
python3 -IB "$tool" review "${job[@]}"
```

3. If you choose to give up that reply, set `SCOPE` to the reviewed
   `scopeSha256`. Keep it for the outcome check.

```bash
python3 -IB "$tool" apply "${job[@]}" --scope "$SCOPE"
python3 -IB "$tool" outcome "${job[@]}" --scope "$SCOPE"
```

The owner serializes the original result and ticket closure. If the
result won, `confirmed` keeps that result, including zero. If closure won,
`abandoned` leaves delivery as `submitted` in the audit. The owner can
record a late result, but it cannot count towards any attempt.

The outcome command reads local evidence only. After an interrupted
operation, `pending` means the operator still needs evidence. Use the
ordinary controller to reconcile. It never submits that message again.
If the ticket is still open, only an explicit apply can close it.
Keep the current kit and approval for this procedure. Reconcile before
revocation or expiry. The operator cannot collect an outstanding result
after closure. Removal erases information needed to check the proposal.
Retiring a handle does not release a borrowed session to another
installation. Its original grant must still be closed.

## Choose a successor

Run the [ordinary controller](control.md#draft-approve-and-run) to collect
the outcome. The task is held after abandonment. Other work can proceed.
Inspect the session, its background jobs, files and external side effects
before assigning anything. Keep any useful work in the appropriate
checkout. Changing the slot does not transfer files.

Open the task. **Reassign and retry** shows eligible slots. Enter, for
example, `3 retry` to authorize a fresh attempt on slot 3. Check its
folder and access. The old session stays unavailable. Both authors are
excluded from independent checks. The new attempt has a new request ID.
If the team is paused, resume it when ready.

If the earlier author used [pinned reviews](branches.md#pin-the-commit-for-review),
choose another slot approved for pinned reviews. Check the original policy
before choosing. An unpinned slot can start a session, but the operator
holds the assignment before sending Work. Its audit reads
`branch_pin_required`.

The shortcut preserves the task's role and check routes. A resumed
assignment still starts a fresh attempt. The shortcut excludes
sub-teams, shared-file baselines and self-checks.
An unresolved operation or a review conflict can also prevent the
shortcut. Inspect pending actions and the approved routes. Where offered,
use **Task settings** and the separate retry control for a different route.
Never treat a missing result as permission to repeat work.
