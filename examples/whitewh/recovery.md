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

## Allow a read-only retry

In the Linux source operator, open a draft task with at least two attempts.
Choose **Task settings → Choose members and roles → Set standby worker**.
Select the read-only alternative for an eligible slot, for example
`3 read`. Only choose this for an inspection safe to repeat and overlap.
Use Work with optional Review or Lead checks. Clear output claims,
delegation and wait rules first. Check the alternate slot's folder,
account and model before approving. The choice restricts both attempts.
Reassigning the draft clears it.

Run the foreground watcher. It can retire a delivered first attempt
with a verified abnormal exit and use one fresh attempt on the approved
alternate. The original delivery stays recorded. The operator reserves at
most three closures per hour. Pausing, an unresolved control command or
a missing origin stops automatic recovery. A stopped watch makes no
progress. The ordinary desktop scheduler still requires manual recovery
after delivery. This choice uses checkpoint 1201 or 1202, or 1301 or
1302 with review notes.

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

### What the native exit check can establish

The source operator inspects one eligible read-only Work assignment per
scheduler step, using the original machine route and a five-second read
deadline. The confirmed start and submitted send must carry the same
authenticated origin. A successful first Codex result can bind a previously
provisional start. Later sends then carry the final conversation ID. A crash
during that provisional first send stays manual. A session name or a newly
observed conversation cannot supply the missing identity.

A fresh `hgs inspect` must match the name, agent, launch, session, run and
conversation. The supervisor must report a timed abnormal exit with code
1–127 and no signal, or a fatal fault signal (4, 6, 7, 8 or 11) and no exit
code. The runtime must be stopped and the process exited. A missing pane,
an ordinary stop, an archive, an idle turn or silence cannot establish this.
Question indexing must be complete and clear. Active subagents, recorded
active or unknown jobs, process diagnostics and contradictory observations
prevent automatic recovery.

The native process list is observational. After exit, Zerus reports
`processes.complete=false` and may return `process_work.count=null` because
a live process tree is unavailable. Neither value establishes that the machine
is idle. The supervisor establishes the original agent's exit. A surviving
detached command or a past side effect can escape this observation. Use the
read-only retry option only for work safe to repeat and safe to overlap.
The instruction forbids edits, side effects and background work. It cannot
sandbox what the agent actually does.

With a matching guest reservation, the operator records the exit notice
and reserves the reply closure durably. A racing original result still wins.
A lost closure reply allows receipt checks only. The next attempt requires
the preapproved standby and unchanged independent checks. No process is
stopped or restarted by the exit check.
