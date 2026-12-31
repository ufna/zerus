# Give selected work to Workroom and take it back

A team owner can try a different scheduler without handing it the team's
history or access to Tasks. This source tool is for the local Teams preview
on Linux. It uses the public Teams and Tasks CLI, the trusted
[session operator](../../docs/provider-sessions.md) and the existing
[Workroom module](../workroom/README.md). Run it from a trusted checkout
with Python 3.11 or later and the working Linux provider sandbox.

The native team stays paused. Workroom manages a separate graph. By
default it starts three new ordinary sessions. For independent checks
the owner can instead select [three existing team members](#use-three-existing-team-members).
On return Teams keeps the original
roster and task documents. It records the final reviewer receipt for each
selected node, places the node on a person hold and leaves acceptance to
the owner. A positive review is a statement by that session. Verify actual
outputs before deciding what to do next. Neither the note nor the receipt
moves a Task to Done. No live member, running attempt or worktree moves.

## Capture history without running a provider

Run the following commands on the team computer as the terminal owner.
Use a private parent directory outside all agent working folders. Set
`TEAM` to the team's UUID. Use a new directory for each capture.

```bash
umask 077
OP=examples/team-handover/workroom_transfer.py
BASE=$(mktemp -d "$HOME/workroom.XXXXXXXX")
python3 -IB "$OP" archive "$BASE/history" --team "$TEAM"
```

This only reads the source. The controller writes a private JSON file
named `archive` and prints its digest and counts. Keep it like other private
session data. It is an inspection copy of the public views. Neither a
backup of the databases nor an authorization to restore them can be
derived from it.

The copy includes the pinned team configuration, roster, queue, journal
and task documents with paged logs and attachment metadata. The CLI must
allow every read, including the journal. If the owner is unavailable, an
ordinary agent cannot substitute its own credentials. The default includes
earlier completed tasks identified by structured intake references.
`--history UUID ...` selects specific additional documents instead. A
missing page, inaccessible history or unresolvable reference stops the
capture. It cannot infer documents the source no longer identifies.

## Prepare and approve a transfer

1. Pause the team. Select 1–16 new, admitted, routed, unassigned To do
   nodes in dependency order. Include all their hard prerequisites, up
   to four per task. Use a queue with branch integration set to `none`.
   Every assignment must be a self-contained, trusted task body on one
   line, at most 120 UTF-8 bytes and 96 characters including the generated
   dependency prefix. Attachments and hand-written dependency prefixes
   are unsupported. Avoid assignments that share output names.
2. For new sessions, arrange an empty disposable folder. Every session must see the same
   files. If using a remote computer, check the shared storage in both
   directions first. The provider does no file synchronization. Pin that
   computer's directory by device and inode. The local path is pinned by
   the tool. Session agents retain their normal account and OS rights.
   The module sandbox does not confine these agents.
3. Save a JSON array in `$BASE/slots.json` with worker A, worker B and
   the reviewer, in order. Replace all identifiers and paths. This example
   uses one computer. To move a slot to another computer, use that
   computer's UUID, add its configured `alias` to the entry, and set
   `expected_directory` in the slot to an array of two integers, device
   and inode on that computer. Use `stat -c '%d %i'` on Linux or
   `stat -f '%d %i'` on macOS. Omitted accounts use local defaults.

```json
[
  {"machine":"00000000-0000-4000-8000-000000000001","slots":[{"agent":"codex","folder":"/srv/example/shared"}]},
  {"machine":"00000000-0000-4000-8000-000000000001","slots":[{"agent":"codex","folder":"/srv/example/shared"}]},
  {"machine":"00000000-0000-4000-8000-000000000001","slots":[{"agent":"claude","folder":"/srv/example/shared"}]}
]
```

```bash
DIR="$BASE/transfer"
python3 -IB "$OP" prepare "$DIR" --team "$TEAM" --nodes 1 2 3 \
  --targets "$BASE/slots.json" --minutes 45
```

### Use three existing team members

Use this option only for self-contained, read-only checks such as
`Verify that 19 + 23 equals 42`. The two workers and reviewer keep their
separate worktrees. No files or worker replies pass between them.
Workroom's standard prompts mention a shared folder. For these sessions
the controller prefixes every task with `Check independently. No file or
team actions.` This counts toward the assignment limits above. Only
approve checks that each member can repeat from the text alone, including
the final review. The instruction does not restrict filesystem access.
Each agent retains its conversation context and permissions.

On the paused team's computer, review the roster using `hgs team status
--team "$TEAM" --bundle --json`. Select three different active members
with no open work. Exclude the lead and anyone stopped by the person.
The first worker's role must match the odd positions in the selected
queue order, the second worker's role the even positions. The third
member must have the `reviewer` role.

For each member, verify the live session and obtain its
[private origin](../../docs/provider-sessions.md#use-an-existing-session)
with `hgs extension provider origin NAME --json`. Match its machine and
launch UUID to the member's `session.machine` and
`session.session_id` (`launch_id:UUID`). Check the session, run and
conversation IDs before approving. Prepare another three-entry targets
file. In each slot specify the member's `agent`, exact `account`, canonical
worktree as `folder` and the complete origin object as `existing`. All three
slots must be local and pinned. Do not mix new and existing sessions.
Keep the targets, review output and transfer directory private.

For example, use the following preparation command in place of the
new-session command above, substituting the reviewed member IDs.

```bash
DIR="$BASE/transfer"
python3 -IB "$OP" prepare "$DIR" --team "$TEAM" --nodes 1 2 3 \
  --targets "$BASE/member-slots.json" --members m1 m2 m3 --minutes 45
```

The approval's project UUID must equal the queue transfer UUID. The owner
checks the exact program digest and parked queue at enrollment, attachment
and send. If the owner fails to pin the program at enrollment, the
controller revokes the grant before any attachment. A pause alone grants
no control. Changed identities stop the transfer. No replacement session
starts. The installation cannot upgrade
or roll back to another program while the queue is parked. The reservation
blocks competing schedulers. People and other authorized senders retain
their ordinary session access.

### Run the reviewed transfer

Read the returned assignments, routes, program digest, deadline and limit.
Inspect `$DIR/draft` locally for the original node IDs, histories and exact
reservation. Only the reviewed assignments and translated dependency
positions go to the board. The approval digest covers the entire draft. Changing any
input requires another review. Before approval there is no reservation,
grant, session or send. This tool runs a private installation separate
from any Workroom installation you have enabled in Settings.

```bash
python3 -IB "$OP" run "$DIR" --approve "$DIGEST" --wait 60
python3 -IB "$OP" status "$DIR"
python3 -IB "$OP" resume "$DIR" --wait 60
```

Set `DIGEST` to the reviewed SHA-256 printed by `prepare`. The controller
reserves the queue through `park-queue`, then enrolls three session slots
and submits the approved board commands under one decision. It budgets
three starts plus up to five sends per assignment, including one
correction and a final independent pass. A wait limit bounds the loop
between steps. An in-progress CLI call can take longer. If the response
is `working`, run `resume` in the same owner context. The foreground
controller must run to collect replies and advance the board. Do not
attach another writer to this installation.

## Recovery and evidence

Keep the original private directory, including the operator journal,
until the owner has reconciled every result. Lost responses are recovered
by the original request identity. `status` reports local progress and
checks terminal record consistency. Use `resume` for full proof checking.
Never manufacture a fresh intent to recover an unknown operation.

- The source reader checks the team revision around each capture. It
  checks task history revisions across pages. The controller compares
  fresh reads before advancing work and before the first positive return.
  Teams independently checks the selected documents under its own lock
  at park and reclaim. Independent edits are possible between those reads.
  An already admitted message can finish after a change.
- The operator keeps command outcomes, delivery and result receipts and
  the prerequisite votes observed before dispatch. The verifier checks the
  exact messages, roles, IDs, dependency order and final reviewer replies.
  It checks the retained audit again after revocation and removal. Only
  then can the owner submit `reclaim-queue`. The private source and
  proof stay on the controller. Never publish this directory.
- If the source changes, a task blocks, a slot cannot be enrolled or the
  owner declines the results, use `python3 -IB "$OP" discard "$DIR"`.
  This revokes the operator and requests an empty return for the exact
  hold. All borrowed nodes remain protected. If an earlier positive return
  won the race, the journal and the original native request settle it.
  `held-for-review` preserves unresolved requests for investigation.
  A disconnected owner can prevent confirmed revocation. Keep that
  directory and retry the same decision when the owner is available.
- For existing members, the controller revokes first, then looks up the
  original owner actions before giving up its keys. Applying results
  requires every admission to settle. If a delivery remains unknown,
  discard can proceed only after the executing owner confirms the
  original sender has exited and more than 65 seconds have elapsed
  since admission. Retry the same discard in the original directory.
  Only an exact `{"status":"unknown","inactive":true}` permits that
  exception. The admission stays unknown. The queue stays paused and
  each returned item remains on a person hold. An agent turn may still
  be running, even after a confirmed delivery.
- Check every session and output before releasing holds or continuing the
  original team. Revocation does not stop agents or undo their work.
  Never reissue an uncertain assignment automatically.

The source reader accepts up to 201 members, 32 active queue rows, 512
journal entries, 32 additional Done documents and 320 history entries
per document. It caps the snapshot at 450 KiB. Preparation reserves one
event and 8 KiB for the park operation. Oversized histories need a
different transfer strategy. No truncation or partial credit is implicit.
