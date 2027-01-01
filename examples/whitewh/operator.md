# Operator guide for WhiteWh Teams

The [team extension](README.md) runs in Zerus. The optional commands here
belong to the same reviewed kit, outside the installed file. Use a private
[source operator](control.md) that you control. Do not direct these commands at a desktop
registry, pass an operator directory to a session, or share live grants.
All examples use absolute paths and a shell in the kit root on Linux.
Review the [five scenario comparisons](compatibility.md) before choosing
a workflow.

## Bring over a team's history

Use a **standalone SQLite backup** of the fork's `teams/teams.sqlite3`,
made while the writer was stopped or through SQLite's backup API. Keep the
original and all its sidecars. Do not copy just the main file of a live
database or delete WAL files to make a snapshot pass. The reader needs
a regular file with no links, journal, WAL or shared memory beside it.

```sh
tool=examples/whitewh/configure.py
python3 -IB "$tool" --slots 6 --snapshot "$BACKUP" --team "$TEAM_ID"
python3 -IB "$tool" --slots 6 --snapshot "$BACKUP" --team "$TEAM_ID" \
  --expect "$REVIEWED_SHA256" --output "$PRIVATE_FOLDER/previous-team.py"
```

The first command shows the selected projection and the exact installation
digest. Inspect both in private. The second command rechecks the input and
creates one new file. Install that file with fresh choices for the
[ordered slots](roster.md). The digest covers all projected history and the
source database fingerprint. Keep the generated program private. Team
names, identifiers, titles and history can contain sensitive information.

Open **Designer → Plan templates → Previous team history**. Choose an
original task number to inspect its dependencies, earlier attempts,
stage verdicts and round numbers. This supports a whole team JSON row
(layout 1) and the split task and attempt tables (layouts 2 and 3).
Archived rows are included. No account, folder, credential, session
handle, result ticket or approval is mapped to a live target. The reader
does not transfer agent conversations, report bodies, user instructions,
project data or a live scheduler.

An uncomplicated draft or pending title can be copied once into an
unreleased standard phase. All dispatch still needs approval of the new
plan. Unknown policy fields, previous attempts, dependencies, checks
and assigned work stay in history. Read the original record before
creating replacement work. An old approved or in-flight attempt carries
no authority to retry a delivery.

The reader accepts at most 1 GiB per database, 8 MiB per JSON row,
32 MiB of selected JSON, 128 phase rows, 512 tasks and 4,096 attempts and
stages together. The complete generated file must fit 512 KiB. Conflicts,
unsupported layouts and oversize histories stop the import. These are
bounds on the importer, independent of how many sessions Zerus can manage.
Newer features use checkpoint versions 101 and 102 to stop older writers.
Keep the same snapshot and slot count across compatible upgrades.

## Auto-accept new drafts in Free mode

Automatic approval starts **off**. Select the last regular phase, choose **Phases
→ Use Free mode**, then **Enable auto-accept drafts** and enter the displayed
phase number. You can enable it on an empty Free draft or an already approved
open Free phase. If the draft contains tasks, review and approve that phase
yourself first. Check the pipeline, worker roles, attempt limit and current
account assignments before opting in.

The plan shows **Auto-accept ON**. **Add and auto-accept** opens the empty
phase with that new task. In an open phase the usual **Add and approve**
action remains available. In **Workflow → Team operations → Lead inbox**,
**Send for auto-accept** asks the Lead about the exact task you entered.
A validated normal or urgent reply can approve it immediately. Only requests
created under the current activation qualify. No other draft is released.
Earlier requests, changes to a pipeline, held retries, template or Designer
edits and session steps retain their manual approval rules.

The provider checks the route and remaining first-pass operations before
sending an automatic proposal and again on the reply. It counts starts once
per missing slot, the Lead consultation, all remaining sends and any work
already reserved. A changed or blocked proposal stays for review. Stale
requests do not become automatic later. Dependency, barrier, output, review
and build gates still apply. The plan's [operation ceiling](quota.md) and any
tighter owner limits continue to apply.

Use **Phases → Turn off auto-accept** to stop future automatic decisions.
Pausing, closing the phase, changing its settings or changing the roster
or workflow policy also retires the opt-in. Restoring those settings does
not restore it. Approved tasks remain approved. Enabling this feature or
admitting a multi-task bundle uses checkpoint level 201 or 202 to prevent
an earlier scheduler from opening it. The opt-in is stored in this team's
checkpoint and survives a restart. A schema migration retires it. Turn it
off before any same-schema replacement and review the new program before
enabling it again.

## Start a separate urgent phase

For an incident that can run before earlier phases finish, open **Phases**
on a released phase with unfinished work or an open Free queue. Choose
**Approve urgent phase**. Check the pipeline and worker slots in the
button. Enter one task, optionally prefixed with dependencies such as
`[1,2] Check service recovery`. Submitting approves that task immediately
in a new parallel phase. Choose **Team operations → Add and approve
urgent task** in an open Free phase to keep the existing barrier instead.

The new phase has its own number, progress and task history. It takes
the current default pipeline, roles and attempt limit, with the original
phase's worker balancing choice. Urgent work has priority over ordinary
ready assignments. It does not interrupt a turn, skip checks, bypass a
waiting decision or release a dependency. Its priority stays urgent.
Use **Phases → Open phase** to return to the original queue, add work
or close it. Closing intake leaves all approved work in place. A later
phase with a barrier waits for the urgent phase too.

Every urgent phase consumes one of the eight phase slots. The limits of
64 tasks and the [approved operations](quota.md) still cover the whole team. Once a separate
phase is approved, the checkpoint uses level 301 or 302 to prevent an
older scheduler from treating that phase as the open queue. Keep a
compatible kit when rotating the provider.

## Give a monitor one urgent action

Approve an open **Free** phase first. The operator can delegate a fixed
urgent instruction or one bundle of **one to five** titles to a trusted
local monitor. The operator chooses each title and their order up front.
The monitor only signals when to queue them. Review the proposed phase,
policy, count, operation ceiling and expiry. Treat each title as a real
agent prompt. This delegation works independently of auto-accept.

```sh
umask 077
tool=examples/whitewh/intake.py
until_time=$(( $(date +%s) + 600 ))
python3 -IB "$tool" plan --operator "$OPERATOR" --title "Inspect failed jobs" \
  --title "Summarize service impact" --limit 3 --expires "$until_time" \
  > "$PRIVATE_FOLDER/intake-review.json"
```

Repeat `--title` in the same order for one atomic bundle. A single
`--title` still requests one task. Each title must be printable, fit both
96 characters and 108 UTF-8 bytes, have no surrounding whitespace and
start with a character other than `[`. The monitor cannot supply text,
dependency lists, stage overrides, files, destinations or options.
Worker selection and checks come from the approved Free phase.

By default the tasks join the same open Free phase. To authorize a
separate urgent phase **without a barrier**, add `--separate-phase` to
both `plan` and `serve`. Review the version 3 scope with
`separatePhase` set to true. Its `phase` number identifies the original
Free queue. Each accepted signal adds one parallel phase for all its
titles. The monitor cannot name a destination phase. The selected page,
original queue and auto-accept setting stay in place. Closing the queue
ends this permission. An existing inline approval cannot be converted.

After reviewing this exact JSON, start a subprocess with private stdin
and stdout pipes. Use the same arguments with `serve` in place of
`plan` and add `--scope "$REVIEWED_SHA256"` from `scopeSha256`. Read the
first JSON reply into memory. It contains a process key. Do not print,
save or log that key. The server refuses to emit it to a terminal.
The trusted parent passes one ASCII JSON object per line, up to 256 bytes
including the newline. Only `key` and `request` are accepted. Generate
a fresh 32-character lowercase hexadecimal request ID per incident and
persist it **before** submission. Save the original review with it.

The result is `applied`, `refused`, `limit`, `expired`, `stale` or
`unknown`. Applied means **every** title was added and approved under one
revision. Invalid routes, insufficient remaining operations or a full plan
reject the whole submission. Existing turns continue. A changed policy,
paused team or closed phase rejects new intake. Repeat an incident only
with its original request ID. The journal preserves the original verdict.

`--limit` counts distinct requests per process, from 1 to 16, within one
hour and the existing grant deadline. The example allows up to three
two-task bundles. Only one multi-task bundle for a given approved scope
can remain unfinished. Wait until all of its tasks are accepted before
signaling a new incident. The accepted bundle count persists across
process restarts under the same scope. Single-title inline watches allow
overlapping incidents. Separate phases allow **one unfinished phase per
reviewed scope** even with a single title. A held task keeps it open.
Choose a limit that fits the remaining phase slots. Other work can use
capacity before a signal arrives. A full plan rejects the entire request.
Stop the process to retire its key. A new process
needs a fresh scoped decision. Run only one server per delegation. A
person with access to the operator itself remains trusted.

If a response is missing, look up the original notification, including
after server exit. This uses no key and never submits a missing request.

```sh
python3 -IB "$tool" recover --operator "$OPERATOR" --request "$REQUEST" \
  < "$PRIVATE_FOLDER/intake-review.json"
```

A missing row reports `absent`. An interrupted notification asks the
guest's journal what happened. An unconfirmed result stays unresolved.
Do not start a second request to resolve the first.

## Separate work areas

Use a cleanly identified local repository with regular tracked files.
Choose a private, pre-existing directory outside any repository, mode
0700. Use a new short key per member or per task attempt. The key must
begin with a lowercase ASCII letter and contain only lowercase letters,
digits and hyphens, at most 48 characters.

```sh
tool=examples/whitewh/integration.py
python3 -IB "$tool" area --repo "$REPO" --branch refs/heads/integration \
  --root "$PRIVATE_FOLDER" --key task-21-1
python3 -IB "$tool" create --repo "$REPO" --branch refs/heads/integration \
  --root "$PRIVATE_FOLDER" --key task-21-1 --scope "$REVIEWED_SHA256"
```

Inspect the first command's repository identity, commit, file totals,
destination and new branch. After approval, the second makes
`refs/heads/whitewh/task-21-1` and a linked worktree with its own index.
It reads raw tracked blobs and preserves executable modes. Hooks,
checkout filters and project code are not needed. Keep the reservation
file and inspect partial state after any interruption. Never repeat an
uncertain create. Worktree cleanup and branch retention are manual.

Select sessions already running in those folders or specify the target
folders in the source operator. The desktop shares one folder per computer
by default. Use **Separate folder** to pick an existing checkout per session.
The source operator can [switch a dedicated worker to one branch per task](branches.md).
Give reviewers the exact repository and commit. There is no folder sync
between computers.

## Queue a reviewed local fast-forward

For a task that must wait for the local branch update before acceptance,
choose the [publication pipeline](publication.md). For an update after
acceptance, choose **release** or a custom pipeline ordered Review, Test,
Build, Lead.
At Build use [runner.py](runner.md) with `--full`, no working-copy overlays.
A pass is required. Finish the same attempt with a successful Lead decision.
Archive-only, manual and affected-only checks cannot authorize this step.

Keep the **original Build ticket** as `$TICKET` for all integration commands.
The later Land ticket has a different purpose. From Build through delivery
of the final Land receipt, keep the same operator generation. An upgrade or
rollback can invalidate the Build evidence and leave publication unresolved.

Operate in an **exclusive checkout window**. Nobody else should switch,
create, remove or rebase a worktree during the update. A Git ref lock alone
cannot prevent an independent checkout. The target must be an existing
direct local branch checked out nowhere. The candidate must have exactly
one parent equal to the current tip by default. For diverged histories,
[prepare a two-parent candidate](candidate.md) and pass
`--merge-from "$FEATURE"` to both `plan` and `queue`. This still advances
the target to an already measured descendant. The reserved ticket is single use.

```sh
tool=examples/whitewh/integration.py
python3 -IB "$tool" plan --operator "$OPERATOR" --repo "$REPO" \
  --ticket "$TICKET" --branch refs/heads/integration
python3 -IB "$tool" queue --operator "$OPERATOR" --repo "$REPO" \
  --ticket "$TICKET" --branch refs/heads/integration --scope "$REVIEWED_SHA256"
python3 -IB "$tool" advance --operator "$OPERATOR" --repo "$REPO" --ticket "$TICKET"
python3 -IB "$tool" status --operator "$OPERATOR" --repo "$REPO" --ticket "$TICKET"
```

Check the proposed old and new object IDs, explicit destination, reviewed
recipe, head, evidence, attempt and generation before queueing. Advance
operates only on the earliest queued record. If the branch changes before
admission, cancel that queued entry with `cancel --operator "$OPERATOR"
--ticket "$TICKET" --scope "$REVIEWED_SHA256"`. A revised commit needs
a new review and full measurement. After admission the ledger records
`unknown` before Git. Status can observe the current tip but cannot
infer a lost receipt from equality. No automatic retry or push occurs.

For the publication pipeline, finish by [delivering the confirmed or
cancelled decision](publication.md#require-a-local-git-update-before-acceptance).
The other release pipelines can accept work before publication. A numeric report identifies
the reporting worker. Only the operator's measured snapshot, full approval
and separate Git transaction bind the accepted attempt to a local update.
