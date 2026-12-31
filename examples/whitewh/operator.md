# Operator guide for WhiteWh Teams

The [team extension](README.md) runs in Zerus. The optional commands here
belong to the same reviewed kit, outside the installed file. Use a private
source operator that you control. Do not direct these commands at a desktop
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

## Give a monitor one urgent action

Approve an open **Free** phase first. The operator can delegate a fixed
urgent instruction to a trusted local monitor. It chooses the instruction
up front. The monitor only signals when to queue it. Review the proposed
phase, policy, count and expiry. Treat the title as a real agent prompt.

```sh
umask 077
tool=examples/whitewh/intake.py
until_time=$(( $(date +%s) + 600 ))
python3 -IB "$tool" plan --operator "$OPERATOR" --title "Inspect failed jobs" \
  --limit 3 --expires "$until_time" > "$PRIVATE_FOLDER/intake-review.json"
```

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
`unknown`. Applied means a task was added and approved for dispatch.
Existing turns continue. A different plan policy or a closed phase refuses
new intake. Each server can admit 1–16 distinct requests within an hour
and the existing grant deadline. Stop the process to retire its key. A
new process has its own budget and needs a fresh scoped decision. Only
run one such server per delegation. A person with access to the operator
itself remains trusted.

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
folders in the source operator. A fresh desktop selection shares one
folder per computer. Give every reviewer the exact repository and commit
to inspect. The scheduler does not automatically change branches or
synchronize folders across computers.

## Queue a reviewed local fast-forward

Choose **release** or a custom pipeline ordered Review, Test, Build, Lead.
At Build use [runner.py](runner.md) with `--full`, no working-copy overlays.
A pass is required. Finish the same attempt with a successful Lead decision.
Archive-only, manual and affected-only checks cannot authorize this step.

Operate in an **exclusive checkout window**. Nobody else should switch,
create, remove or rebase a worktree during the update. A Git ref lock alone
cannot prevent an independent checkout. The target must be an existing
direct local branch checked out nowhere. The candidate must have exactly
one parent equal to the current tip. The reserved ticket is single use.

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

A task can be accepted before its publication. A numeric report identifies
the reporting worker. Only the operator's measured snapshot, full approval
and separate Git transaction bind the accepted attempt to a local update.
