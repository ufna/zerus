# Run WhiteWh from the Linux source kit

For a local team with one shared folder and agent defaults, the
[graphical launcher](launcher.md) can perform setup, scheduling and
proposal review without terminal commands.

Use [control.py](control.py) from the root of the verified ZIP. This creates
one private [source operator](../../docs/provider-sessions.md) independent
of the desktop registry. Never point it at a desktop installation or its
registry. It works with the bundled SDK, Python 3.11+,
`/usr/bin/bwrap` and working unprivileged user namespaces. Each owner
needs a compatible Zerus `hgs`. Keep the kit and the CLI unchanged for
the lifetime of this installation.

Review the kit before use. A grant allows instructions in real sessions
with their existing OS access. Selecting a working directory leaves other
files accessible. Use disposable work and accounts first. Keep the operator,
config, generated source and any receipts in private storage outside all
repositories and working folders. Use absolute paths without symlinks.
Run one coordinator at a time. Never copy or restore a live operator.

## Prepare a review

Use Bash in the kit root and a new private directory. Choose a fresh
operator name and leave it absent. The commands below assume a private
terminal. Keep task text, imported history, paths and identity data out
of public logs. Never put secrets in task text or command arguments.

```bash
umask 077
PRIVATE_FOLDER="$HOME/whitewh-private"
mkdir -m 700 -- "$PRIVATE_FOLDER"
OPERATOR="$PRIVATE_FOLDER/team"
CONFIG="$PRIVATE_FOLDER/config.json"
tool=examples/whitewh/control.py
realpath examples/whitewh/whitewh.py
realpath "$(command -v hgs)"
cat /proc/sys/kernel/random/uuid
date -d '+30 minutes' +%s
```

On each **owning computer**, check these two read-only responses privately.
Verify `sessionAuthority.api` is `session.owner/1` and take the machine UUID
from `owner` in the second response. Follow native permissions if an agent
caller is refused.

```bash
hgs extension provider --describe
printf '{}\n' | hgs extension provider access --json
```

Create `$CONFIG` as a private regular file, mode 0600. Use a single UTF-8
JSON object up to 128 KiB with unique keys. The program limit is 512 KiB
and the local executable limit is 512 MiB. Replace both file
paths, the new project UUID, the Unix expiry, all four machine UUIDs and
the project folders below. The example requests **four new sessions** on
one computer, using configured account and model defaults. Use an existing
project UUID when applicable. The `0` expiry intentionally refuses installation.

```json
{
  "program": "/absolute/kit/examples/whitewh/whitewh.py",
  "cli": "/absolute/path/to/hgs",
  "project": "d1517168-af1d-4c84-b49b-61d543471f23",
  "expires": 0,
  "limit": 32,
  "targets": [
    {"machine":"790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715","slots":[{"agent":"codex","folder":"/absolute/project"}]},
    {"machine":"790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715","slots":[{"agent":"codex","folder":"/absolute/project"}]},
    {"machine":"790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715","slots":[{"agent":"codex","folder":"/absolute/project"}]},
    {"machine":"790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715","slots":[{"agent":"codex","folder":"/absolute/project"}]}
  ]
}
```

* The order is Lead, workers, Reviewer. Use one slot per target. The
  supplied provider takes four targets. A private [generated program](roster.md)
  takes 3–16. Up to eight machines can participate. Verify `maxTargets`
  before using more than eight on a machine. Each agent is `codex` or
  `claude`. Set `account` and `model` inside a slot to pin those choices.
  A new slot with both set can also pin `effort`, for example `"effort":"high"`.
  For a new local session you can instead pin a [direct server](../../docs/provider-sessions.md#choosing-a-model-server)
  and exact model. Omit the account and effort for that slot.
  If enrollment reports `owner_settings_unsupported`, the team cannot
  run. Update the CLI on the selected computer before resuming enrollment.
  If the approved CLI itself has changed, revoke with the verified new
  CLI and review a fresh installation. The operator never drops a pin.
  Use an existing canonical folder. Local device and inode are pinned.
* To reuse a session, require `existingSession` support and obtain
  `hgs extension provider origin NAME --json` on its owner. Verify all IDs,
  folder, account and conversation independently. Put the **complete**
  returned object under `existing` inside that slot. It must describe a
  unique live original session. A failed attachment has no launch fallback.
  Omitting `existing` authorizes a fresh launch.
* For a remote machine add its trusted SSH `alias` beside `machine`.
  Verify the alias, host key, owner ID and installed CLI independently.
  The operator uses the [SDK routes](../../docs/provider-sessions.md#one-operator-decision).
* Expiry is within 24 hours. `limit` is 1–128 starts and sends combined
  for the stock program. For 129–1,024 use a [matching generated
  program](quota.md) and review that exact limit.
  An attachment counts as a start. Optional `per_hour` limits each owner
  to 1 through `limit` operations per rolling hour. Plan for retries and
  checks. The provider's displayed capacity is independent of this grant.

## Install after review

```bash
python3 -IB "$tool" plan --operator "$OPERATOR" --config "$CONFIG"
```

`plan` contacts no owner and creates no operator. Inspect every field
of `scope`, especially the ordered sessions, program and CLI SHA-256,
folders, budget and expiry. `originSha256` covers the complete original
identity including its private fingerprint. Set `REVIEWED_SHA256` to the
reported `scopeSha256` **only after independent approval**. This digest
covers the entire displayed scope. The next command contacts owners and
persists the grant. It starts no work.

```bash
python3 -IB "$tool" install --operator "$OPERATOR" --config "$CONFIG" --scope "$REVIEWED_SHA256"
python3 -IB "$tool" status --operator "$OPERATOR"
```

If a reply is lost, check `status` on that exact directory. Continue an
`active` installation directly. For `enrolling` use `enroll --operator
"$OPERATOR"` with the same tool. It reuses the saved approval and original
keys. Never create a replacement to resolve an uncertain enrollment.

## Draft, approve and run

On Linux, [connect this source console](console.md#connect) to the running
Zerus desktop to review the plan, recent builds and proposed operator
decisions. A desktop display alone never pumps the queue. Choose one
scheduler for the operator.

`view` shows one page including each offered action's `id` and optional
`input`. Copy the top-level `offer` from that response into `ADD_OFFER`.
It identifies one exact page for ten minutes. Another view replaces it.
Use only listed actions. For an ordinary input include `--value`. For
an action with a `document` descriptor pass the exact reviewed UTF-8
file on stdin instead. In **Designer** on an unchanged, empty team,
`import-plan` accepts a team JSON file up to 65,536 bytes.

```bash
python3 -IB "$tool" command --operator "$OPERATOR" --offer "$IMPORT_OFFER" \
  --id import-plan --document-stdin < "$PLAN"
```

This only creates drafts. Verify the SHA-256 displayed in Designer
against the file you reviewed and inspect the plan before approval.
The installed program must support the requested slot count and
message size. If needed, use [New team](new-team.md) to prepare a new
installation. The source operator can accept a measured Build route.

```bash
python3 -IB "$tool" view --operator "$OPERATOR"
python3 -IB "$tool" command --operator "$OPERATOR" --offer "$ADD_OFFER" \
  --id add --value "Write an introduction in intro.txt"
python3 -IB "$tool" view --operator "$OPERATOR"
```

Before approving a Standard phase you can [require particular models and
reasoning levels](models.md) for individual tasks or independent checks.
Check the whole [phase](README.md#run-a-first-phase), selected workflow
and all tasks. Copy this **new** offer into `APPROVE_OFFER` if you want to
release the phase. The default `docs` pipeline sends the task to a worker
and then an independent reviewer. Commands only change the provider's
records. A running coordinator can dispatch approved work on its next cycle.

```bash
python3 -IB "$tool" command --operator "$OPERATOR" --offer "$APPROVE_OFFER" --id approve
python3 -IB "$tool" run --operator "$OPERATOR" --steps 12
python3 -IB "$tool" audit --operator "$OPERATOR" --limit 10
```

**Only `run` and `watch` pump and step the provider.** With an approved
[branch policy](branches.md) they also prepare the worker's Git branch
before sending Work or Verify. They can start sessions and send
messages, including approved Lead consultations before a phase is released.
`run` performs 1–128 cycles, one by default. Each pumps outstanding receipts
and at most one new owner action, then runs a bounded provider step.
There is a one-second wait between cycles. Owner calls can take longer.
Repeat `run` while `active`. It stops early when idle, blocked or waiting
at a gate. Review the page and actual outputs before proceeding. Check
native prompts in the owning sessions. No trust or tool prompt is answered
by this command. No background service continues when the command exits.

### Watch approved work in the foreground

Use `watch` to progress through ordinary waits and [Free intake](operator.md#give-a-monitor-one-urgent-action)
without starting a new process for each group of cycles. Set `GENERATION`
to the installation UUID returned by `install`. Supplying this optional
pin refuses a different installation before scheduling. Always provide
`--seconds` from 1 to 86,400. The original grant deadline still applies.

```bash
python3 -IB "$tool" watch --operator "$OPERATOR" --generation "$GENERATION" \
  --seconds 900 --until-done
```

In another terminal you can inspect the page, offer commands, revoke the
grant or submit a previously reviewed urgent instruction via the intake
companion. One scheduling process owns the operator at a time. A second
`watch` or `run` returns `coordinator_busy`. Views and intake keep their
own short SDK lock. The watcher acquires no extra grants, answers no
prompts and makes no gate decisions.

The operator waits up to one second to open the display while a worker is
busy. A `display_busy` error occurs before the request reaches the display.
Wait for the current scheduling cycle and read a fresh view. If the reply
to an earlier command was lost, check its original offer with `outcome`.
Never repeat that command on the strength of a busy or unavailable reply.

When a member [waits for a condition](README.md#let-a-member-work-on-something-else),
`run` may return `parked` with task numbers and the earliest `wake` in
Unix seconds. Use `watch` to wake the team without new page activity.
An external wait also needs its [observer](conditions.md). The observer
settles only that wait. Keep the scheduler running to dispatch work.
Inspect the [owner queue](attention.md) for missing receipts or held tasks.

The watcher waits a second between advancing cycles and backs off to eight
seconds for unchanged receipts. While Free intake is open and idle, it
checks the latest journal entry every two seconds. New decisions wake the
provider on the next poll. Closing intake lets the team finish. Add
`--until-done` to return as soon as the plan is complete. Without it,
completed plans also wait for further decisions until the time limit.

An [independent phase](README.md#choose-the-build-gate-before-approval)
can keep the watcher active while a task waits for a decision. Check
**Waiting for you** during the run. The ordinary watcher reports
`stop: gate` once the parallel work drains. If a member finishes while you
are reviewing a page, refresh and check the new revision before deciding.

Read the single final JSON object's `stop`, `generation`, `steps` and
`status` fields. The latest redacted report includes counts and pending
operation IDs when available.

| `stop` | Operator action |
| --- | --- |
| `gate` | Inspect `gate`, `build_task` and `build_attempt`. Use the [Build handoff](#build-handoff) for Build or Land. For `command`, [review the committed script](command-stage.md). Open **Waiting for you** for a personal decision. |
| `draft`, `paused`, `blocked` | Inspect the page and audit. Address the decision before starting another watch. |
| `done` | Inspect the finished work. |
| `deadline`, `signal` | Scheduling has stopped. Inspect any outstanding receipts before continuing. |
| `inactive` | Check grant status and expiry on this exact installation. |

Ctrl+C and SIGTERM wake idle polling. A cycle already in progress may
finish its current SDK operation and record the result after a signal or
deadline. Neither event revokes the grant. An unresolved input, replacement
CLI or changed installation stops scheduling. Check the original audit
before resuming. Never repeat an uncertain delivery.

### Lost replies and private audit

Save each offer and action **before** submission. For a missing or `unknown`
reply check the original offer once the process exits.

```bash
python3 -IB "$tool" outcome --operator "$OPERATOR" --offer "$ORIGINAL_OFFER"
python3 -IB "$tool" audit --operator "$OPERATOR" --decisions --limit 20
```

`applied` means committed. `stale` and `refused` require a fresh review.
An outcome lookup retires an unused offer. `unknown` leaves the action
uncertain. Never resubmit it to learn the result. A fresh `view` includes
`unresolved` for an undecided page command. Use that exact reference with
`outcome`. Resolve a pending [intake](operator.md) or [runner](runner.md)
notification with its original companion. The SDK retains up to 256 settled
page receipts. Read audit pages with `--limit 1` through `100` and pass
the returned `after` to `--after` on the same audit stream.

Each successful invocation prints one private JSON object up to 128 KiB.
Check its `status` even on exit 0. Exit 2 reports a short error on stderr.
An error during a live action gives no proof of non-delivery.

### Build handoff

For a `build` stop, compare `build_task` and `build_attempt` with the task
on **Workflow → Waiting for you**. Use fresh offers and actions `workflow`,
then `waiting`. The ticket stays hidden in console output. From that page
save it once in a **new** file beside the operator, mode 0600.

```bash
BUILD_FILE="$PRIVATE_FOLDER/build-1-1"
python3 -IB "$tool" view --operator "$OPERATOR" --build-file "$BUILD_FILE"
TICKET=$(cat -- "$BUILD_FILE")
```

Use that value privately with the [build runner](runner.md). Keep the file
through verification and, when selected, the [local Git update](publication.md).
The same original build ticket is needed for that update. At Land you can
recover it from **Workflow → Waiting for you** with the same command and
a new private filename. Do not log the ticket or reuse it on a later attempt.

## An assignment has no reply

For a confirmed Work delivery, [review the original request](recovery.md).
An explicit decision can close one ticket and hold the task without
closing unrelated sessions. Assign a successor only after inspection.

## Stop and remove

To pause an active phase, use a current page offering `pause`. This is a
single offered command. Existing reservations can still start or finish
when you explicitly run more cycles. A watcher returns at `paused`. Use
`run` to collect pending results until `pending` is empty. To resume,
use the newly offered `resume` action. Stopping the loop leaves the grant
active. To fence admissions immediately, go directly to `revoke`.

```bash
python3 -IB "$tool" quiesce --operator "$OPERATOR" --offer "$PAUSE_OFFER"
python3 -IB "$tool" run --operator "$OPERATOR" --steps 3
python3 -IB "$tool" revoke --operator "$OPERATOR"
python3 -IB "$tool" status --operator "$OPERATOR"
```

Whenever possible resolve uncertain page and notification outcomes before
revocation. A `closing` state needs another `revoke` after connectivity
returns. If a Dev update replaced the executable, `changed_cli` stops
owner contact. Verify the replacement at the original absolute path and
check `sha256sum` against the approved build. To authorize this binary for
**one revocation attempt only**, use

```bash
python3 -IB "$tool" revoke --operator "$OPERATOR" --new-cli-sha256 "$REVIEWED_CLI_SHA256"
```

Enrollment and dispatch keep the original CLI digest. If you cannot
verify that binary or the coordinator is unavailable, use each
[owner's suspension controls](../../docs/provider-sessions.md#stop-a-module-on-this-computer).

After `revoked` use `python3 -IB "$tool" remove --operator "$OPERATOR"`
for logical removal. Revocation prevents further guest outcome lookups.
If `status` still reports `unresolved: true`, review the private audit and
append `--acknowledge-unresolved` only if you accept losing the ability to
settle those inputs. Their outcomes stay unknown. Never infer permission
to repeat them. Audit and user state remain. Already admitted work can
finish. No agent is stopped and no working folder is deleted.
