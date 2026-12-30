# Change scheduling policy without restarting the workers

The example keeps one installation, two ordinary agent sessions and a
single private job history. It replaces the running program and switches
back while work is still queued. Each transition waits for the outstanding
delivery to settle. The old program cannot start new work while staging.
The guest that takes over reads the last result from the original receipt.

## Try it with no model account

Run from the checkout root on Linux with tmux, Bubblewrap and the local
CLI build. The first exercise uses private scripted terminals. The second
uses a private Teams store and the actual Teams scheduler with modeled
terminal availability, submission and task observations.

```bash
export HGS_TEST_BIN="${CARGO_TARGET_DIR:-$PWD/target}/debug/hgs"
export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1
cargo build --locked --bin hgs
python3 -IB -m unittest discover -s examples/team-handover -v
python3 -B tests/scheduler_transfer.py
(
  set -eu
  messages=$(mktemp)
  trap 'rm -f -- "$messages"' EXIT
  cargo test --locked --bin hgs --no-run --message-format=json > "$messages"
  runner=$(python3 -B scripts/ci/check-no-person-fixture.py --cargo-messages "$messages" --print-unit-tests)
  python3 -B tests/scheduling_fixture.py --test "$runner"
)
```

## What changes during the run

[Relay team](relay_team.py) owns the dependency graph, numerical checks,
alternating worker selection, views and its version 1 checkpoint. Only the
order among eligible jobs changes. Each selector takes an ordered list of
numbers. Neither selector needs a session name, account, task document or
command channel.

| Active program | Choice from the ready jobs | Results on the same pair | Remaining operations |
| --- | --- | --- | --- |
| [First ready](first_ready.py) | 1, 2, then 3 ahead of 4 and 5 | 19, 23, 49 | 5 |
| [Last ready](last_ready.py) | 5 and 6 ahead of 4 | 36, 102 | 3 |
| First ready, restored | 4 ahead of 7, then 7 and 8 | 30, 107, 161 | 0 |

Worker 1 receives jobs 1, 3, 6 and 7. Worker 2 receives jobs 2, 5, 4 and 8.
A hard dependency requires a confirmed answer. Job 8 needs the results
of 4 and 7. Its answer therefore includes work scheduled by both programs.
Each worker has returned a first result before the first switch. This matters
for a fresh Codex whose conversation only becomes known on its first turn.

## What an operator must preserve

[Build](scheduler_release.py) the two programs separately from reviewed
sources. Pin both digests outside the guest. Keep the same installation,
approved project, targets, slots, expiry and rate limit. See the
[trusted source operator](../../docs/provider-sessions.md) for the scope
and isolation limits. The operator runs on Linux. An agent operating
on another computer still needs its own native owner.

1. Approve both releases and the allowed switch sequence. The first program
   has a total budget of ten operations including the two launches.
2. Keep one controller. Before staging, call `verify(host, approved, draining=True)`.
   It checks the ordered history against the bounded audit and looks up exact
   receipts. Only the final delivered send can have an unread answer.
   A plausible computation alone is insufficient.
3. Call `session_update.upgrade` for the approved second program. After
   job 6 use `session_update.rollback` for the original digest. While pending,
   use only `pump` and `session_update.resume` on the same installation. After
   a lost acknowledgement reopen it and inspect the existing transition.
   Never resubmit the operation or create a replacement installation.
4. Before stepping the successor, require `verify(host, approved)` to return
   the same checkpoint bytes. All owner receipts must now be complete.
   The successor records the outstanding result and chooses the next job.
   A rollback keeps the newest work, including the other program's choices.
   Rebind the view registry. Old selections cannot identify new member tabs.
5. On a missing or inconsistent receipt stop dispatch and retain the evidence.
   Follow [update recovery](../../scripts/extensions/provider_lab/updates.md).
   A missing receipt after the guest persisted its intent does not authorize
   another send. This example assumes a trusted operator with exclusive
   access to the installation. It does not protect against local tampering
   by a process with the user's OS rights.

The [scripted exercise](../../tests/scheduler_transfer.py) kills the staging
process twice after the pending transition is committed. It checks all ten
original request IDs, the member identities on both surfaces, the three
generations and the monotonic budget. The executing computers and workers
remain available. This test makes no claim about killing a native agent,
adopting an existing built-in roster or changing package identity.

## Reuse the policy in bundled Teams

The [native fixture](../../src/desktop/teams/actor/tests/scheduling.rs)
calls the Teams actor on a private roster. The lead pauses routing after the
initial handout. It offers two ready task positions and two eligible worker
positions to the [isolated selector](lead_selector.py). The selector receives
no IDs from the store and has no access to the session port.

The lead checks the offer again. It holds the earlier alternative, routes
the selected node to the selected worker with unchanged dependencies and
write set, and resumes. Returning the remaining work to native scheduling
preserves the shared-file exclusion and hard dependencies. Reopening the
store and submitting the exact route again must return its original receipt.

This is a test of advisory placement on routable ad-hoc work. The native
lead retains authority. The service reserves the four handouts. The fixture
models their delivery and task progress. Hold, route, resume and release
are separate native operations. A real integration has to preserve each
receipt, handle concurrent edits and respect other owners' pauses and
holds. The selector has no right to take over an approved plan or an
in-flight attempt.
