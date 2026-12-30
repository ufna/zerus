# Choose a new worker for a specific attempt

Use this when an active task needs a different worker. The scheduler may
make that choice within its existing scope. The team retains the task and
all of its history. A late report from the previous worker must never
stand in for a report from the replacement.

## Read and decide

1. Read `hgs team queue --team ID --limit 50 --json`, following the cursor
   for the intended node. Keep its exact `task` object with project and
   UUID. Read `hgs team status --team ID --json` for available members and
   `hgs team evidence --team ID --node N --json` for the revision and
   `active_attempt`. Stop if the task is held, disputed or already has a
   pending decision.
2. Read `hgs task get UUID --project PROJECT --history-limit 20 --attachments metadata --json`.
   Use the task's `history_revision`. The current attempt must match the
   evidence. A submitted assignment can still be waiting for the worker
   to start. Require the running phase if the policy depends on that fact.
3. The trusted adapter builds the input for [replacement.py](replacement.py)
   from these reads. Pass `team`, `node`, `task`, `history_revision`,
   `expected_revision` from evidence, `attempt` and `member` from
   `active_attempt`, and an ordered `candidates` list of eligible member IDs.
   Exclude the current worker. Only include workers in the approved scope.
4. Save the original reads privately. Call `stage(new_directory, snapshot)`
   and retain the returned token separately from that directory and the
   guest. For this example the caller trusts the exact program and list
   once. Rebuild the input from fresh reads before
   `choose(directory, snapshot, token)`. Changes invalidate the proposal.
   [The guest](select_worker.py) receives only the election and candidate
   handles. It chooses by rendezvous hashing and has no host operations.
   Neither the task text nor the roster enters the guest. The caller
   validates membership, seals the choice and prepares an unsubmitted
   request. It has no second implementation of the selection policy.

## Submit once

The lead or owner saves the returned request and sends it unchanged on
stdin to `hgs team reassign-attempt --json`. A request has this shape.

```json
{
  "request_id": "3cad87f0-04e6-5810-89ef-c9b4d6619eb2",
  "team": "35a91fbf-82e8-4375-b231-c8f0cee74e63",
  "expected_revision": 42,
  "node": 7,
  "task": {"project": "example", "uuid": "8ffe52c1-bc68-4f3d-b8fa-70b523c168a8"},
  "history_revision": "a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4",
  "from_member": "m1",
  "attempt": "f030bdde-e65a-415a-83e4-208196e9b451",
  "member": "m2",
  "reason": "Replace unavailable worker"
}
```

Teams checks the current task under the project lock, including the
history revision, executor, attempt, team generation, submitted delivery
and current observation. The usual permission and role checks still apply.
The success receipt records a decision. Check the subsequent handout,
delivery and start separately. The original process may still be running.

If the command response is lost, use the same request and caller to
recover its receipt. Never issue another handout to recover an unknown
delivery. On a refusal refresh the source before considering any new
decision. An older CLI may lack this operation. Do not retry with plain
`reassign`, which lacks these attempt checks.

## Reproduce the exercise

Run the [Linux commands](README.md#run-the-private-exercise) including
[replacement_fixture.py](../../tests/replacement_fixture.py). The private
fixture reads each arithmetic prompt from its Tasks document. It starts
one attempt, kills the controller after the selector saves its choice,
then recovers the exact request and checks the Teams receipt across a
store restart. Both the original and the replacement return 42. The first
report is deliberately processed after the new attempt starts, before the
replacement reports. Only the latter reaches review.

A separate reviewer recomputes 19 + 23. Its recommendation leaves the
dependency closed until the owner accepts and the source completes the
task. The existing replacement session then receives one request for
42 + 42. The owner accepts 84 and verifies the second task is Done.
There are three session starts and four sends. Each installation closes
its own grant and retains receipts.

The fixture uses the Teams writer and replica with a simulated owner,
member terminals and integration records. The two calculators and reviewer
use separate session grants. CI uses scripted agents. Delaying collection
of the original answer models late arrival. The exercise does not migrate
a live roster, kill a real team member or give the selector control over
native task writes.
