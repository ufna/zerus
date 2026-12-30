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

## Place work through the current lead

[The lead tool](lead_route.py) runs from a trusted source checkout on Linux.
It uses the active lead's local CLI. Keep the tool, interpreter and its private
records under trusted control. Only the selector file is guest code. Review
and pin that file independently before the first call.

Use a running team with **lead routing**, an enabled queue, its normal
default pipeline, at least two active members of the implementer role with
no open work and two admitted, unrouted To do tasks. Submit work from
the lead with `hgs task add --team TEAM` without a role or pipeline. Do
not use a team that needs its planning stages reordered. The tool refuses
partial queue reads and considers at most 32 entries. It excludes tasks
with existing routes, holds, dependencies, write sets or assignments.
A place in this offer does not prove a free terminal. The native service
determines actual handout eligibility, including the task's current stage.

Run as the bound lead in a session turn. A direct person request in that
conversation cannot be used for this operation. Use an absolute path for
`policy` and a fresh directory name below a private persistent directory
outside the checkout. The operator reads `HGS_EXECUTABLE` or uses `hgs`
on its trusted PATH. Use a CLI supporting `route --session-only --check`.

```bash
tool=examples/team-handover/lead_route.py
policy="$PWD/examples/team-handover/last_ready.py"
python3 -IB "$tool" prepare "$decision" --team "$team" \
    --policy "$policy" --sha256 "$approved_digest"
python3 -IB "$tool" apply "$decision"
python3 -IB "$tool" check "$decision"
```

The operator checks the revision around the queue read. The guest receives
one-based positions for each list, in queue order and by member ID. It
runs under Bubblewrap and has no host calls. The operator binds its choice
to one task UUID, one roster member, the native pipeline, role, original
lead session, team and revision. It prepares no other write. No approval
dialog is required per route. Use a new directory per independent decision.

| Result | Next step |
| --- | --- |
| `prepared` | Apply that decision or run `cancel` on its directory. |
| `routed` | Observe actual delivery and the worker's pinned report through Teams. Routing alone proves neither. |
| `stale` | Discard the choice. Review the current offer before preparing a new decision. |
| `unavailable` | Check eligibility, scope, CLI and sandbox. No placement was issued by this invocation. |
| `unknown` | Preserve the directory. Use `check` with the original lead. Never create a replacement for an unresolved request. |
| `cancelled` | Nothing was issued. Return to ordinary routing. |

The operator writes the complete request before calling Teams. A crash
between that write and the CLI call can leave a decision unknown. Once
issued, even another `apply` or `cancel` can only recover the existing
receipt. The private directory contains native identities and must survive
restarts. An altered request cannot recover a different assignment with
the same UUID. An old journal entry alone cannot prove the payload.

To return control, settle any issued decision, cancel unused drafts and
let the same lead resume ordinary routing. No team pause, hold, policy
daemon or new worker binding needs to be removed. The tool never accepts
reports. Already assigned tasks keep their original native attempts.
The same lead can consult a different approved selector on the next offer.

### Live acceptance

1. Record the lead and both member session keys. Route one task without
   an assignee, verify its report and accept it. Enqueue two more tasks.
2. Prepare a selection. Intervene with a hold and release by the owner.
   Even if the visible choices are identical, the old selection must fail.
3. Prepare again. Interrupt the controller after the native commit and
   before its local receipt. Recover the exact decision. Check that the
   same request ID with another assignee cannot recover it.
4. Verify the selected worker's actual report and accept it. Route the
   remaining task ordinarily. Match each native handout ID to exactly one
   applied attempt and one report by its original member. Verify acceptance,
   the unchanged roster and preservation of the first task's history.
5. Repeat with work pending across a service update. Keep results from
   a mocked terminal, a real model and the separate standalone scheduler
   exercise distinct.
