# Lend pending work to an independent scheduler

A paused team can reserve up to 16 queue tasks for a trusted operator.
The operator runs a separate [scheduler](scheduler.py) using the existing
[session/1 port](../../docs/provider-sessions.md). The module receives
numbers and edges. Zerus never sends the task documents, roster or
operator credentials to it. Do not give a native agent a working folder
or account that it should not access.

This example handles only disposable arithmetic tasks. Run it on a Linux
operator with Bubblewrap. Each executing computer must support
`session.owner/1`. The built-in team, CLI, task writer and desktop must all
use the updated sources. Finish the transfer before downgrading. Older
writers can edit separate task documents before encountering a team
database guard.

## Reproduce the exercise

Follow the [build and test commands](README.md#run-the-private-exercise)
from the root of the same checkout. The last two commands in that subshell
run the queue tests and the scripted exercise. For a separate operator run,
use the absolute path of the approved CLI. Use the exact task titles
`Add 19`, `Add 23`, `Add 7`, `Add 11` and `Add 13` in order. The task text
for each is `Add this value to the results of its dependencies.` Set the
two dependency lists from the table and leave attachments empty.

The test creates a private owner and roster, five actual task documents
and a graph. No personal team or online model is needed. It uses two
scripted terminals through the session owner. It terminates a disposable
operator process with SIGKILL after the first checkpoint and resumes
from the same journal before the next admission.

| Task | Inputs | Scheduler action | After the owner resumes Teams |
| --- | --- | --- | --- |
| 1 | 19 | Worker A returns 19 | Held for owner |
| 2 | 23 | Worker B returns 23 | Held for owner |
| 3 | 1 and 2, plus 7 | Worker A returns 49 | Held for owner |
| 4 | 3, plus 11 | Outside the budget | Waiting for 3 |
| 5 | 13 | Outside the budget | Available to the original team |

The test reopens the original store, compares roster, queue and task
histories, replays the original return and reserves task 5 once.
The owner sees results in the Teams journal. A result cannot represent a
member's report or mark work Done. A separate Tasks decision is still
needed. Releasing a person hold allows new work on the original task.

## Operator contract

1. As the team owner, pause and wait for open work, effects, decisions,
   cards and intake to settle. Choose a queue without branch integration.
   Read `hgs team status --team ID --json`, the queue and each exact
   `hgs task get UUID --project PROJECT --history-limit 80 --attachments metadata --json`.
   Inspect all required pages. This example only handles small, complete
   snapshots. Select admitted, unassigned, unheld tasks in To do with no
   earlier work, write paths or special review routing. Include every hard
   predecessor. Soft edges, cycles and incomplete graphs are refused.
2. Save a fresh lowercase UUIDv4 and exact JSON for `hgs team park-queue --json`
   on stdin. Supply `team`, `expected_revision`, `request_id`, `program` (the
   approved module SHA-256) and `items`. Each item carries `node`, `task`
   with `project` and `uuid`, `history_revision` and `deps` (ascending direct
   predecessor IDs). This only reserves the source. Verify the resulting
   `queue_transfer` in status against the original request and revision.
3. [queue_bridge.stage](queue_bridge.py) prepares a disabled draft from
   that hold, the snapshot, one or two approved targets with one slot
   each, a deadline and a count of jobs. The snapshot contains `team_id`,
   `project`, `team` and the selected `tasks` with their history revisions.
   The fixture also compares roster, journal and queue. Keep the approved
   digest outside the draft. Pass it to `activate` with fresh source reads.
   Each slot permits one new launch. Each job costs one send. One operator
   approval covers those effects. A page or session tab cannot grant them.
4. Call `step` with the original directory, CLI and fresh source reads.
   The scheduler selects the first eligible item, alternating targets.
   It saves its own checkpoint and polls the exact effect ID. On a lost
   response, reopen the same operator directory. Never create a new
   installation to resolve an uncertain effect. A changed input blocks
   import. The Teams reservation prevents automatic assignment but cannot
   prevent an independent owner edit from Tasks.
5. The [verifier](queue_proof.py) matches the decisions, delivery receipts,
   computation and order against the original graph and rechecks the
   retained audit after removal. The operator then submits the unmodified
   handback with `hgs team reclaim-queue --json`. It includes a new fixed
   `request_id`, `team`, held `expected_revision`, `transfer` and ordered
   `results`. Each result carries `node`, a distinct send receipt UUID and
   one line of up to 128 bytes in `note`. Teams checks the original graph
   and task versions. It trusts the operator for remote evidence.
6. Before activation, cancel the draft through `bridge.cancel`. After
   activation, `queue_bridge.abandon` first revokes the grant. An unresolved
   effect requires reconciliation. Never treat a Teams return as proof
   that the operator stopped. An owner discard with an empty `results` list
   retains a person hold on every borrowed item, even after an unrelated
   task edit. Only the owner can release those holds. On a lost Teams
   response, repeat exactly the original request under the same identity.
