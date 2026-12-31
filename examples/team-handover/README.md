# Hand a reported task to an independent reviewer

To preserve team history and give selected pending tasks to two workers
and a reviewer, see [Workroom handover](workroom.md).

For a scheduler that takes pending work and hands back a partial queue,
see [the queue exercise](queue.md). To replace the worker on an active task,
see [the replacement exercise](replacement.md). To change scheduling
policy on a running pair of sessions and return with the latest history,
see [the scheduler switch](scheduling.md). For an existing team, use the
[lead's placement tool](scheduling.md#place-work-through-the-current-lead).

This source example lends one review from a paused Teams queue to an
isolated Python module. It runs one new session and sends it one question.
The module checks the numerical answer and recommends acceptance or return.
The owner retains the original team, all members, the task, its attempt
and the final decision. The owner can discard the recommendation. There is
no shipping control for replacing the whole scheduler.

## Responsibilities

- **Teams** pauses intake, pins a ready report, fences team changes and
  checks the same attempt and history on return. A normal pause alone
  allows reports to arrive. Tasks can still receive independent edits
  during a transfer. Any history change invalidates the recommendation.
- **The trusted operator** keeps one private directory per transfer and
  runs [bridge.py](bridge.py) and [proof.py](proof.py) outside the guest.
  It stages a bounded, disabled copy, compares it with fresh source reads
  and grants exactly one slot, two requests and an expiry. It alone sees
  the roster and journal. Keep the directory, including the operator
  database, until all permissions and outcomes have been checked. Never
  recreate or copy a live installation to recover a missing reply.
- **The module** [check.py](check.py) receives the transfer ID, two
  operands and the reported number. It sends only the operands to the
  reviewer. It uses the existing [session port](../../docs/provider-sessions.md).
  The module gets no team database, result ticket or approval key.
  The native agent has its normal OS access. Use a disposable folder,
  an approved account and synthetic inputs.
- **The executing computer** admits each original request, binds the
  result to the session and records revocation. A confirmed delivery alone
  cannot produce a recommendation.

## Run the private exercise

Use Linux with tmux and working unprivileged Bubblewrap. From the repository
root, build the CLI and the unit-test executable from the same checkout.

```sh
cargo build --locked --bin hgs
export HGS_TEST_BIN="${CARGO_TARGET_DIR:-target}/debug/hgs"
export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1
python3 -IB -m unittest discover -s examples/team-handover -v
(
  set -eu
  messages=$(mktemp)
  trap 'rm -- "$messages"' EXIT
  cargo test --locked --bin hgs --no-run --message-format=json > "$messages"
  runner=$(python3 -B scripts/ci/check-no-person-fixture.py --cargo-messages "$messages" --print-unit-tests)
  "$runner" handover_tests
  python3 -B tests/handover_fixture.py --test "$runner"
  "$runner" queue_transfer_tests
  python3 -B tests/queue_handover_fixture.py --test "$runner"
  "$runner" replacement_tests
  python3 -B tests/replacement_fixture.py --test "$runner"
)
```

The [fixture](../../tests/handover_fixture.py) owns a disposable Teams store
and task replica. It uses test identities, a modeled member terminal and
an actual task report command. It compares all of the small fixture's roster,
team, queue, journal and task history after reopening the store. A scripted
reviewer returns a result through the real local session owner. After removing
the module the fixture tests an independent acceptance and a repeat of the
ordinary completion write. Its integration record is synthetic.

The [queue suite](../../tests/queue_handover_fixture.py) first checks recovery
of a partial result with the arithmetic scheduler. It then runs the
[Workroom scenarios](../../tests/workroom_handover_fixture.py) in a fresh
process with the same native test executable. Both the changed-input discard
and the verified return must pass.

An additional [native contract](../../tests/test_team_handover_native.py)
needs the keyless Codex contract runner, the marked owner fixture and the
same sandbox prerequisites. It is an opt-in test. A refusal to establish
an owner is a failed prerequisite.

## Teams commands for an operator

These two commands are local owner operations on the Teams preview. Use
matching current writers on the owning computer. Finish or discard the
transfer before downgrading. Older writers do not understand the hold.
A database trigger protects the team revision and desktop intake, but
cannot fence a legacy writer that edits a separate task document first.

1. Pause the team as its owner. Wait for in-flight work, pending decisions,
   unsettled deliveries, owner cards and task intake to settle.
   Read `hgs team status --team ID --json`, the queue and
   `hgs task get UUID --project PROJECT --history-limit 80 --attachments metadata --json`.
   Use the task's project identifier, UUID and history revision exactly.
2. Save the original JSON and a fresh UUID before submitting
   `hgs team park-review --json` on stdin. The request has
   `request_id`, `team`, `expected_revision`, `node`, `task` (an object with
   `project` and `uuid`), `history_revision` and `program` (the lowercase
   SHA-256 of the approved module). The example uses a v4 request UUID.
   The command grants no session access. Read the resulting
   `review_transfer` from status and verify its transfer ID equals that UUID
   and its revision equals the current team revision.
3. Stage the review with `bridge.stage`. Use the source shape in
   `external_review` in the fixture. The example refuses partial pages or
   a draft larger than 512 KiB. Only use the reviewed test case. Compare
   fresh reads before `bridge.activate` and every `bridge.step`.
   Before activation, `bridge.cancel` is sufficient. After activation,
   `bridge.abandon` first fences the owner. It will not report a clean
   discard with an unresolved effect. Preserve the journal and investigate.
4. On success, the operator verifies both request receipts, the result,
   source, program and generation and confirms revocation and removal.
   Submit the exact output from `bridge.release` to
   `hgs team reclaim-review --json` on stdin. It carries a new persistent
   `request_id`, the team, held revision as `expected_revision`, node,
   original `transfer`, send request UUID as `receipt` and a single-line
   `note` of up to 1024 bytes. To discard, supply a null receipt and an
   empty note. Never infer revocation from releasing a Teams hold.
5. The journal records an operator-supplied recommendation. Teams checks
   the source again and does not attest the remote receipt. A discard
   works even after an independent task edit. The team stays paused in
   either case. Review current evidence and use normal Teams decisions.
   For a lost reply repeat only the original request with identical
   arguments and actor. Never start a second worker to settle uncertainty.
