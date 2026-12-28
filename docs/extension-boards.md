# Add a task board and coordinate a release

A package can add a page to **Boards**, a **Board** tab to Sessions, or
both. Zerus renders the controls and stores the records on this computer.
The package receives no task text, messages or session API. Someone with
access to the local desktop can use the same commands from an AI agent.

| Slot at minor 0 | Query | Required grant | Visible records |
| --- | --- | --- | --- |
| `workspace.page/1` | `board.tasks/1` | `board.tasks.render/1` | All tasks in this installation's board |
| `session.tab/1` | `board.assigned/1` | `board.assigned.render/1` | Only tasks explicitly linked to the selected computer and conversation |

These are separate contracts. A package version orders updates. Check support
using `hgs extension describe` and the installed desktop's compatibility
review. The Zerus build number alone says nothing about either contract.

See [retired planner history](extension-team-engine.md) for old packages
that contributed `team.engine/1`. Their ordinary board operations remain available.

## Try it

In an empty directory, make and inspect a [sample](../crates/extension-contract/examples/board.json).

```sh
hgs extension create ember.board board > board.json
hgs extension dev board.json
hgs extension validate board.json
hgs extension board --describe
```

For a workspace alone, compose this draft with `hgs extension compose -`.

```json
{"id":"ember.board","version":"1.0.0","contributes":[{"id":"queue","query":"board.tasks/1"}]}
```

Review the file in **Settings → Extensions** or follow the
[installation guide](extension-author.md). Enable the reviewed version.
Use **Boards** to choose a provider and create a task. Open a session's
**Board** tab and create another task there. The second task appears in
both places. Changing the assignee preserves the link. Moving to a
different conversation changes the tab's selection. An unbound workspace
task never appears in a tab. A tab requires a stable computer and conversation
identity. A subagent activity view does not supply one.

An assignee is a label. It grants no authority, sends no notification and
starts no agent. A binding is a local association, not proof of membership.
The CLI accepts synthetic UUIDs without looking up a live session. Use board protection to assign work to a specific credential. The host
provides these operations independently of the package render permissions.
It accepts no extension-provided program, path, agent or shell command.

## Operate from an agent

Use one UTF-8 JSON object per call, up to 8192 bytes. Pass a regular local
file or `-` for stdin. The offline check validates the request syntax only.
It never opens the store or predicts whether a transition will succeed.
Unknown, duplicate and null fields are rejected.

The following shell example uses jq and Python 3. It reads the current
installation and writes one **new** task after you choose to run the last
command. Use an unused task ID. Save the exact request before submitting.

```sh
set -eu
hgs extension installed > installed.json
jq -e --arg id ember.board '
  .revision as $p | .packages[] | select(.id == $id and .enabled) |
  {api:"board.tasks/1",id,digest,packageRevision:$p,action:"list"}
' installed.json > list.json
hgs extension board list.json > page.json
jq --arg rid "$(python3 -c 'import uuid; print(uuid.uuid4())')" \
   --slurpfile board page.json '
  . + {action:"create",revision:$board[0].revision,requestId:$rid,
       task:"review-42",title:"Check the release notes",assignee:"Reviewer"}
' list.json > create.json
hgs extension board --check create.json
hgs extension board create.json
```

The desktop checks the installed package ID, digest, enabled state, safety
policy and specific contribution on every operation. Use the top-level
`revision` of `installed` as `packageRevision`. The board has a separate
`revision` shared by all its views. Task and access decisions advance it once. Each build has its own revision.
Both the event and the task change commit in one SQLite transaction.

For a tab, use `"api":"board.assigned/1"` and include `binding` on every
call, including history, events, writes and receipts.

```json
{"machine":"10000000-1111-4444-aaaa-000000000001","conversation":"20000000-1111-4444-aaaa-000000000001"}
```

Omit `binding` entirely for the workspace. A change to another conversation
may advance the board revision and make an open tab stale. It cannot
return that conversation's task, event or receipt in the tab.

### Read and resume

All successful responses include `apiVersion: 1`, `kind: "zerus-board"`,
the request's identity fields, action and current board revision.

| Action | Additional fields | Result |
| --- | --- | --- |
| `list` | optional `cursor` | Up to 20 tasks, latest creation first |
| `history` | `task`, optional `cursor` | Up to 20 events on one task, newest first |
| `watch` | `revision` | `changed` reports a different board revision |
| `events` | `after`, initially 0 | Up to 20 events in increasing revision order |
| `receipt` | `requestId` | Original committed event under `receipt` |

For list and history use `next` as the next request's `cursor`. Subsequent
inserts do not move earlier boundaries. For events, process each page
before saving `next` as `after`. On the last page use the response revision.
Pin the installation and scope. Stop on a changed package revision,
check the installation and reload the snapshot before resuming. Never
carry a saved position across removal and reinstallation.

### Write and reconcile

Each task write requires `task`, the current board `revision` and a fresh
`requestId`. UUIDs must be nonzero, canonical and lowercase. Task IDs match
`^[a-z0-9][a-z0-9_-]{0,63}$`. Trim nonempty text. Title, assignee and
note limits are 160, 60 and 500 Unicode scalar values. Only notes allow
line feeds. Control and direction override characters are rejected.

| Action | Extra fields | Effect |
| --- | --- | --- |
| `create` | `title`, `assignee` | New ID becomes `todo` with attempt 0 |
| `start` | none | `todo` becomes `working`, increment attempt |
| `submit` | `note` | `working` becomes `review` |
| `return` | `note` | `review` becomes `todo`, keep report |
| `reassign` | different `assignee` | Any unfinished task returns to `todo` |
| `accept` | none | Advance to the next stage or mark the last one `accepted` |
| `link` | `link` | Associate an unfinished task with a native task |
| `unlink` | none | Clear that reference, leaving the native task untouched |

On success compare `receipt.requestId`, `receipt.task`, `receipt.action`
and `receipt.revision` with the intended change. On an uncertain result
never replay the write. Query the original receipt under the same pins.

```sh
jq '{api,id,digest,packageRevision,requestId,action:"receipt"}' create.json |
  hgs extension board -
```

If the receipt is absent or ambiguous, inspect task history and current
state before making any new decision. `conflict` also covers a reused
request ID, unavailable task, incorrect binding or invalid transition.
For `stale`, reload both revisions. For `permissions`, check the enabled
package and grants. A `busy` response means another operation held the package
lock and this request did not reach the board. Wait for the next read,
refresh both revisions and review the action. Never automate write retries.
For `storage`, inspect the private store before continuing. The CLI reports a fixed hint and a field path where possible.

## Design the workflow

Use `hgs extension board --describe` to check `workflowVersion: 1` for
ordinary staged tasks. This field predates package-defined routing. Page
and tab API majors stay independent of host command versions. The following
examples show **additional fields**, to be merged into the pinned base
request. Never reuse sample identifiers as request IDs.

On a board without a package policy, optionally supply 1–12 distinct stage names of up to 60
characters. In the desktop choose **Add stage** and **Link a Zerus task**.
A link records the selected computer, project key and native task UUID.
Opening it requires a matching project on the selected computer. It cannot
send a task to an agent, change the native task or start another session.

```json
{"stages":["Build","Check"],"link":{"machine":"10000000-1111-4444-aaaa-000000000001","project":"sample","task":"20000000-1111-4444-aaaa-000000000001"}}
```

Include both `stage` and `attempt` from the row on all later writes to a
staged or protected task. The first pair is 1 and 0. Start increments
the attempt, including after a return or stage transition. The report
and review receipts retain the stage they concern. Reassignment returns
the current stage to todo. A link change keeps the current stage and status.

### Package-defined review rules

The [workflow starter](../crates/extension-contract/examples/workflow.json)
uses `board.workflow/1`. Look for that API under `packageWorkflow.api` in
`hgs extension board --describe`. Its presence in a manifest raises the
required minor of `workspace.page/1` to 1. Check the actual desktop's review
too. Ordinary boards keep minor 0. No new permission is granted.

```sh
hgs extension create ember.workflow workflow > rules.json
hgs extension dev rules.json
hgs extension draft rules.json > draft.json
```

In the draft, `examples.workflow` from `hgs extension describe` supplies the
same starting point. Only the `board.tasks/1` contribution may specify
`workflow`. This policy also applies to tasks created on its session tab.

```json
{
  "api": "board.workflow/1",
  "maxRounds": 2,
  "stages": [
    {"id": "implement", "onReturn": "implement"},
    {"id": "verify", "onReturn": "implement"}
  ]
}
```

Change the second `onReturn` to `verify` to repeat verification instead of
sending the work back to implementation. Use a new package version for an
update. Run `hgs extension compose draft.json > revised.json` and compare
the results of `hgs extension dev` for both files. Look at
`contributions[0].example.returnAtFinalStage`. The preview evaluates a
first-round return with the same rule as the board.

* Declare 1–12 distinct stage IDs using the contribution ID syntax. A
  return can target the current or any earlier stage. A pass advances one
  stage. The last pass accepts the task. There is no automatic approval.
* Read `list.workflow` for new tasks. On creation supply the exact IDs in
  order, here `"stages":["implement","verify"]`. Mismatches fail with
  `conflict`. Do not send the policy, round or outcome in a request.
* Read each task's own `workflow`, `round` and `escalated`. Existing tasks
  retain their rules across updates and package rollback, including older
  tasks created without a policy. Stage changes do not reset the round.
  A new attempt starts each time an assignee starts work.
* The round budget is 1–8 per task. Before the limit, return increments
  the round. On the last round, return pauses the task in review with
  `escalated: true`. Further acceptance and return are blocked. A lead
  reassigns it to restart at stage 1, round 1. Attempts keep increasing.
  On protected boards, change the member ID or switch between a member
  and lead assignment. Changing just the display name cannot restart it.
* The receipt records the source stage and round, then `nextStage`,
  `nextRound` and `escalated`. Read the current task for its latest state.
  An offline replica checks each event against that task's original rules.

For the [modularity benchmark](team-extension-design.md#run-the-routing-comparison)
two independent local packages use identical task IDs and different return
destinations. It exercises only synthetic data.

## Control access

Protection is an explicit, one-way choice per installation. The local
main window retains owner access. The CLI has no owner flag. Protect
the workspace before sharing a credential. Only the successful protect
or grant response reveals the new token. Pass it in the `token` field
through private stdin. Never put it in argv, logs, screenshots or a task.

| Workspace action | Additional fields | Result |
| --- | --- | --- |
| `protect` | revision, requestId | Require tokens on CLI reads and writes, issue first lead token |
| `members` | none | Up to 128 active member IDs and roles |
| `grant` | revision, requestId, role | Issue a `lead` or `member` credential |
| `revoke` | revision, requestId, memberId | Invalidate another credential immediately |

Use `credential.memberId` for assignments. Only that member can start
and submit the assigned task. Omit memberId on create or reassign for
lead work. Members can read the board. Roles do not isolate task text
from other members. Owners and leads manage membership and review reports.
On protected boards the submitting identity cannot accept or return its
own work. This separates credentials, without proving there are two people.
A lead can issue another credential. The model assumes a trusted local
account and SSH access to the board host. It cannot isolate users who can
edit that host's files.

The reply's actor and epoch identify the caller. Read list again under a
new credential. Membership receipts never recover the secret. After losing
a grant response, inspect the receipt, revoke the new ID and issue a new
grant. After losing initial protection, do this from the owner window.
Revocation leaves assignment history intact. Reassign abandoned tasks.
Delegation and jobs are suspended if a version drops the workspace.

## Resume on another computer

The authoritative database stays on one computer. Obtain its enabled
package pins and a board token there. An agent can stream its prepared
JSON to these commands using an existing, configured SSH alias. No
remote shell text comes from the manifest.

```sh
hgs extension board --remote ALIAS -
hgs extension board --remote ALIAS --replica release -
hgs extension board --offline release
hgs extension board --offline release 21
```

Start with `{"action":"sync","after":0}` plus the pins and credential.
Each page provides up to 20 ordered events and the **current** row for
each affected task from one snapshot. Rows can already reflect later
events. Use events for history and replace rows by ID. Membership changes
and filtered scopes can leave gaps in revision numbers. Without a named
replica, merge `resume` (epoch and after) into each subsequent request.
Continue while `next` exists. Use the final resume pair on a later refresh.

With `--replica NAME`, always submit after 0. A short local name accepts
lowercase ASCII letters, digits and hyphens. The CLI resumes automatically
and commits one page, its current task rows and the cursor atomically.
A failed read leaves the previous cursor usable. A new installation,
credential, binding or source needs a new replica. Explicitly review new
package pins before continuing after an upgrade. No automatic write replay.

The private cache under `extension-board-replicas-v1` in the local state
directory holds at most 512 events plus current task rows, with a SQLite
limit of 65,536 pages. Offline reads return 20 rows ordered by first
observation. Pass the returned `next` number as the optional final argument.
A cache can be incomplete or stale. Revocation prevents further reads from
the source and cannot recall previously downloaded data. The CLI stores
neither request credentials nor a queue of offline writes.

## Run a reviewed build

Open a working task and expand **Build package**, or inspect
`hgs extension runner --describe`. The built-in recipe `manifest/1`
composes and checks one exact local draft in a fresh private directory.
The worker selects its own file. Only the approved digest, job metadata
and result cross the board connection. The manifest stays with the worker.
A receipt records an authenticated report, not independent evidence that
a remote artifact is correct. Validate the returned manifest before use.

1. Produce a draft with `hgs extension draft FILE`. Hash the exact draft
   bytes with SHA-256. A lead sends `action: job` with task, stage,
   attempt, revision, requestId and `job` containing op `enqueue`,
   recipe `manifest/1` and lowercase `sha256`. The request ID is the job ID.
2. On the assigned worker, construct the runner's `stdinExample` with
   fresh pins, credential and request ID. Use the job ID and revision 1.
   Run `hgs extension runner --remote ALIAS --draft FILE --sha256 HEX`.
   Omit the remote option on the board host. This single-use worker
   claims, obtains admission, checks the manifest and reports completion.
3. Read `action: jobs` with task and `job` containing `op: status` and
   the job ID, or `op: latest` for the latest job. Inspect the receipts
   before another decision, especially after any lost reply. Each job
   transition uses a fresh request ID and the last observed job revision.
4. Cancel before admission to stop a queued or claimed job. After admission
   cancellation requests draining. Only the worker confirms drain. A
   120-second lease expiry produces an unknown outcome. Check the original
   worker before the lead resolves it as abandoned. No automatic requeue.

There is one open job per task, up to 32 open jobs and four leased workers
per board. At 256 jobs only older terminal jobs behind the current board
revision can be evicted. Active jobs block task transitions and normal
replacement. Incident policy can freeze access immediately. A blocked
package can still be disabled or removed. A retained queue requires review
when access returns. No build automatically approves, signs or publishes.

## Storage and recovery

Each installation gets a private database in `extension-boards-v1` beside
the package store. Disabling, updating and rolling back keep the board.
An update or rollback starts disabled. A version without the matching
contribution has no access to the retained records. Removal disconnects
the database. Reinstallation starts a new board even with the same package
ID and digest. Disconnected files are retained locally.

Schema 2 upgrades version 1 on first access. Previously submitted reports
are attributed to the local actor. Older hosts refuse the upgraded database.
Keep a consistent backup of the entire private package store and board
directory together while there are no writers. A missing database or an
installation mismatch stops access. Restoring an older coherent backup
can lose subsequent decisions. The local journal is not a remote replica.

The first successful creation of a task with package rules upgrades that
board to schema 3 in the same transaction. Existing rows need no rewrite.
Earlier desktops refuse schema 3. Older hosts that cannot decode a workflow
in the current or rollback manifest can also refuse the entire package list,
even with the package disabled. Keep a consistent pre-upgrade backup and use
a compatible host to manage these packages. Rolling back a package does not
downgrade its board database.

For [retired planners](extension-team-engine.md), keep the private
`extension-handoffs-v1` directory in that same backup. A schema 4 board
is disarmed and advanced to schema 5. Earlier desktops refuse the entire
upgraded board. Use a current desktop to settle its outstanding jobs.
