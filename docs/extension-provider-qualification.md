# Can an independent provider run a team?

The [session widget test](extension-host-design.md#test-a-host-change-with-two-independent-modules)
covers selection, display and local view changes for data packages.
An external process still needs its own replaceable views, durable
commands and native effect admission. None of the live execution criteria
below can be satisfied by a counter or a simulation alone.

**Open qualification test.** The [host design](extension-host-design.md)
owns the delivery plan. This map uses the [WhiteWh comparison](team-extension-design.md#why-a-second-engine-needs-its-own-records)
as a source of requirements. The links describe one revision of the fork.
They establish no runtime compatibility. Zerus still selects its
[Teams service at compile time](../src/desktop/team_extension.rs).

[WhiteWh Teams qualification](whitewh-qualification.md) covers the independent
provider, existing sessions, draft edits, build evidence and the selected
fork revision. It lists remaining differences by feature. The [queue
handover](../examples/team-handover/workroom.md) has a narrower purpose.
It lends pending work to Workroom and preserves its owner's records.

## Who owns each operation?

| Provider responsibility in WhiteWh | Available in Zerus | Generic capability still to prove |
| --- | --- | --- |
| Persist [tasks and attempts](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/model.rs#L2438-L2592), migrate the [store](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/store.rs#L566-L588) | Boards have a [fixed schema](extension-boards.md#storage-and-recovery). Residents have [2 KiB of private state](../src/extension_tools/service/protocol.rs). | Isolated data per installation, stable identity across compatible updates, migration and recovery. Keep the [Tasks writer](extension-host-design.md#who-can-change-a-task) private. Optional links convey no authority. |
| Schedule [dependencies](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/plan.rs#L331-L365), [review rounds](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/pipeline.rs#L396-L445) and [external waits](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/park.rs#L89-L124) | [Timers and sampled status](resident-services.md#execution-and-storage) can miss transitions. | Resumable lifecycle events, explicit gaps, fresh snapshots and authenticated results. Idle proves no completion. |
| Choose [roles and model policy](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/catalog.rs#L20-L95), assign and replace workers | [Linux resident preview](resident-services.md) targets local Codex. [Grant validation](../src/extension_tools/service/resident.rs) excludes start with reply. | Compose observe, start, send, interrupt and result for separately authorized targets. The host resolves account and model eligibility, holds credentials and verifies launch identity. |
| Route [remote reports](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/member_outbox.rs#L1-L23) and select the [project workspace](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/project_workspace.rs#L1-L35) | [Remote board sync](extension-boards.md#resume-on-another-computer) and [local checkout creation](resident-services.md#start-in-a-separate-worktree) are separate. | Bind each handle to its owning computer. Resolve session and checkout independently. Verify leases, transport identity and receipts at each owner. |
| Design [graphs](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/client/src/ui/teams/TeamDesigner.tsx#L26-L64), participant tabs and a separate [Session Workflow](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/client/src/ui/sessions/WorkflowTab.tsx#L1-L36) | A [resident page and primary session tab](../client/src/extensions/residentWorkspace.ts) show bounded rows and actions. | Host-rendered navigation, paged lists, forms and graph edits with revision checks. Scope tab actions to the selected conversation. |
| Choose [build brokers](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/broker.rs#L1-L27), [test runners](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/test_runners.rs#L1-L12) and [merge order](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/merge_queue.rs#L1-L10) | [Reviewed board builds](extension-boards.md#run-a-reviewed-build) handle one manifest recipe. [Revision desk](../examples/revision-desk/git-review.md) uses the operator's Git access. | Independently authorize execution, artifact access and publication. Bind jobs to immutable inputs and verified runner identities. A report receipt proves neither inspection nor artifact correctness. |

## Installed result channel

The [owner inbox](provider-results.md) accepts an integer directly from
the original local Claude or Codex worker. A trusted operator registers
the generation, work digest and worker. Results survive loss of the
provider or its terminal. The worker needs no waiting agent. On another
computer the operator must contact that owner separately. This isolates
result intake from the authority to launch, deliver or interrupt.

## Contract v0 hypotheses

The [offline trust trial](extension-provider-lab.md) exercises two different
schedulers with one decision per installation, a shared synthetic authority,
and explicit results. The [source operator](provider-sessions.md) can
start ordinary workers and send messages across computers with separate
authorization. Each executing CLI must support [session.owner/1](provider-sessions.md#owner-protocol).
Test local suspension during a partition, denial of a delayed start, a lost
reply, and rotation with the original hourly window and worker allocation. A passing source
operator test establishes orchestration on ordinary sessions within one
operator's grant. It cannot certify replacement of the desktop Teams
implementation or distribution of executables. This procedure grants no live access by itself.
A process running with the user's OS rights
could act outside the host. A private channel alone cannot confine it.

* Negotiate each operation by major and minimum minor version. Issue opaque
  handles bound to publisher, digest, installation generation, project,
  computer and permitted operation. The host authenticates the caller.
  Expose no raw IPC, shell, credentials or caller-selected authority.
* Test a scoped grant in a simulator first. Limit accounts, targets,
  operations, concurrency, hourly effects and lifetime. Require one grant
  decision per installation and scope, zero further prompts within those
  bounds and refusal outside them. Current native confirmations remain required.
* The owning computer rechecks authority and target, reserves a unique
  request against exact input, then records the outcome. Reconcile only
  that request. Never replay an effect on a lost response. Keep its
  outcome unknown until proven otherwise.
  Acknowledge revocation only after every affected owner fences new effects.
  Show pending revocation while an owner is unreachable.
* Page turn, attention, exit and result events by cursor. After a gap,
  refresh state and recover outstanding results by request ID. Rebinding
  requires verified lineage and fresh authority. A late reply cannot
  advance a replacement attempt.

## What the process trial establishes

[Relay and Tide](../examples/relay/README.md) cover independent storage,
graph changes, selection lifetime, command recovery and optional remote
test markers. A real team needs a provider principal at each owner. One
operator decision should bind approved program, installation, project,
computers, eligible accounts, operations, rate, concurrency and lifetime.
Check that binding at admission, reserve before dispatch, and fence each
owner before acknowledging revocation. A result must authenticate the
producing computer and exact worker launch, original request, recipient
installation and immutable body before advancing a provider cursor.
A restarted worker requires explicit verified continuity or a fresh handle.

A trusted script can already act for the agent running it with guarded
sends and waits. That agent owns the wait. The script runs with the
user's OS rights. A completed wait carries a body-free delivery receipt.
In particular, testing composition through that CLI cannot establish an
autonomous, revocable provider principal.

After expiry or a fence the lab keeps the first late result with the original
request for operator reconciliation. It leaves the cursor and outstanding
work unchanged. A retry of an already accepted result must match exactly.

## What survives removal of the two implementations?

The CLI, client core and live Tauri desktop have a build-only qualification
mode. Distribution builds, installers and the CLI's in-crate Rust tests use
the default `bundled-workflows` feature. **Never install the qualification
binaries or open a real profile with them.** Use a disposable home, XDG
directories, terminal socket directory and private session bus, explicit
absolute `HGS_CONFIG_DIR` and `HGS_STATE_DIR`, no peers and the matching CLI.
The reduced desktop requires absolute CLI config and state directories.
It still searches PATH for the executable. Pass `--hgs "$core"` explicitly
for a window test. The directory check alone does not isolate a profile.

On Linux, use a clean checkout, an installed regular CLI and desktop,
the normal desktop build dependencies, `npm ci` in `client` and a reusable
Cargo target directory. Run from the repository root.

```bash
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bash scripts/extensions/qualify_workflows.sh
core="$CARGO_TARGET_DIR/debug/hgs-core-qualification"
(cd client && npm exec -- vitest run src/ui/providers src/extensions/workflows)
```

The [script](../scripts/extensions/qualify_workflows.sh) archives HEAD
without the two providers, their command handlers, task delivery and
routing, task control ledgers, team observation, client models, screens,
stores and IPC adapters.
Cargo still resolves optional manifests. The missing planner, task board
and mobile task editor contain only a compile error in this copy. The script
compares both dependency graphs, including video, then builds a CLI and a
live desktop with packaged assets. The Vite opt-out applies only to builds.
The native packager checks that both halves agree. Never pair a reduced
native client with the ordinary development server.

The CLI checks cover discovery, forwarding, service refusal, swarm refusal,
watch, package validation and child startup. The two pairs run the same
data-package trace using each desktop as its CLI's local package helper.
A matching trace covers those package operations. Opening a window,
exercising a provider view and running an independent scheduler are separate
tests. Unused shared Rust helpers can produce warnings in qualification.

### Passive service handover

[The handover test](../tests/test_desktop_handover.py) replaces a private
copy of the running CLI twice. The regular service initializes a disposable
database. The reduced CLI starts the same service actor with
`desktop qualify-passive` on Unix. The regular CLI then returns. Readiness
requires a status reply with the expected PID, configuration and a fresh
epoch. Each successful start advances the generation once. A task result
lookup works on both regular runs. The middle run admits only status,
watch and a plain ping over authenticated local IPC.

The test also crosses the maintenance heartbeat, kills its own passive
process, and restarts the full service. For a focused run on Linux or
macOS with both binaries already built, use

```bash
HGS_TEST_BIN="$HOME/.local/bin/hgs" ZERUS_REDUCED_CLI="$core" \
  python3 -B tests/test_desktop_handover.py -v
```

The test owns a private temporary home under the system /tmp directory,
with no peers. The reduced service requires an existing owner lock, free
socket path, exclusive handoff and notification host access, current
schema, a revoked writer and passive or revoked ownership. Compatibility
checks cover indexed pending rows and budgets, including task messages
and retained inputs. Even partial optional task-control tables require
the regular service. Missing evidence, prepared ownership or outstanding
work prevents takeover. The service advances only the service identity
and the revoked writer's matching epoch in one transaction. It then
sets SQLite query-only mode. Only the full service migrates and recovers
the original ledger. A queued task message test verifies exact receipt
preservation on refusal and recovery as unknown without replay.

### Background handover with an independent provider

The same Unix test also replaces a regular `serve --background` process
with `desktop qualify-background` and restores the regular service.
Each process must obtain the production presence writer fence. A second
writer must fail. The middle process runs the sampler and reads local
fleet packets through the ordinary supervisor. The test waits for packets,
checks the sender identity and requires the old process to exit before
starting the next one. Another run kills the reduced process after its
first local packets and verifies that the original service recovers the
presence writer without gaining desktop privileges. The fixture disables
the detached listing indexer. A separate archive catalog refresh can run
independently when archives exist. This check covers the local watch
supervisor and presence worker, not every possible helper. The
temporary profile has private paths, no peers and, on Linux, no display or
session bus. Failure to acquire the fence or to prove that configuration
must preserve both the epoch and generation.

Background ownership covers presence and the local fleet reader only.
It cannot confer authority to approve or execute desktop operations.
The reduced actor requires an untouched passive desktop ledger, refuses
prior ownership or revocation and keeps the effect journal revoked. It
has the same three IPC operations as the passive trial. Never run this
mode on an installed profile.

The reduced sampler must report a running writer and either a published
observation or unknown inputs. A transient unavailable status is retried.
A failed worker or write cannot qualify. Headless Linux often reports
unknown inputs. On macOS, the production sampler can read the interactive
desktop's aggregate lock and idle state. Only the disposable profile
receives writes.

Run the combined proof on Linux with Bubblewrap, private tmux support,
a verified installation of the ordinary CLI and desktop, and client
dependencies present. The script checks the frozen ordinary binaries
against the same installation record and reads the desktop build identity.
Wait for both installers to finish if an update split the pair. The report
names both source commits. A different ordinary commit (`sameSource:
false`) qualifies a transition across versions. Only `sameSource: true`
qualifies both assemblies from the same commit.

```bash
ZERUS_TEST_BWRAP=1 bash scripts/extensions/qualify_workflows.sh
```

In the [combined trial](../tests/test_provider_cutover.py), the ordinary
CLI exports a private project of 30 queued tasks. Foundry owns the
[mapping](../examples/foundry/README.md), source history and new execution
plan. The test compares complete records across export, since reading
histories can rotate the CLI index. It then freezes the built-in files
throughout execution. An independent operator uses the stripped CLI for
all sessions. It swaps the background service during a pending upgrade,
restores it at the build pause and rolls back the provider. The
[repository companion](../examples/provider-build/README.md) checks
authority for a single local result ref. The test checks the original
records again after removal. Tide continues with a separate store.
Run both Teams preview settings. Terminals answer by script. No user
project, untrusted executable, remote Git mutation or existing branch
update is part of this test.

Registration, automatic restart into this mode, in-place task conversion
and swarm synchronization remain unavailable.
The replica handshake reports unavailability. The reduced CLI keeps
ordinary archive refresh, account evidence, native session checks, data
packages and compatibility readers. The retired package archive decoder
`zerus-team-planner` is separate from the live `zerus-team-plan` engine.
Distribution builds retain both products.

## Installed session provider

Use the ordinary CLI built from this checkout. With a private tmux socket
the Workroom fixture exercises a stale folder refusal, installation, one
approval, two dependent tasks, exact result receipts, three ordinary
member tabs and revocation during work. A second run selects two Codex
slots and a Claude reviewer, edits two prerequisites through the display
port and checks their receipts before admitting the dependent send.
The native dialogs and the models are simulated. Run the bridge tests
separately.

```bash
export HGS_TEST_BIN="$HOME/.local/bin/hgs"
case "$(uname)" in
  Linux) export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1 ;;
  Darwin) export ZERUS_LAB_MAC=1 ;;
esac
python3 -IB -m unittest discover -s examples/workroom -v
python3 -B -m unittest scripts.extensions.provider_lab.test_session_desktop -v
python3 -B tests/test_provider_workflow.py WorkroomDesktop -v
(cd client/src-tauri && ZERUS_TEST_DESKTOP_PROVIDER=1 cargo test --locked --lib local_provider::)
```

In a live test use [the three-file assignment](../examples/workroom/README.md#run-a-small-team)
in a fresh folder. Compare the files with their instructions. Move a
queued task from its member tab and reject its old edit ticket. Change
one output before review. Require a return, a correction and a new
decision with distinct request IDs. Verify a second independent tool
retains its own data across disable and removal. This test covers local
session control. Track multi-computer scheduling, migration and the
independent provider test separately.

For the mixed-computer check, make a clean shared directory visible at
both computers and check a round trip before launch. Use an ordinary
Codex on each computer and a Claude reviewer. Set an explicit account
for one slot. Inspect all three new run IDs. Add three tasks without
dependency syntax. Use **Edit dependencies** to make task 3 depend on
tasks 1 and 2. Require both accepted reviews before the third assignment.
Compare the three outputs byte for byte from both computers and request
a fresh verification. Without corrections expect three starts, three
assignments and six review receipts with distinct request IDs. Disable,
check stale tick refusal and verify the original sessions stay open.
Retire only the test runs. Record native UI, operator and live agent
coverage separately if the harness connects below a native dialog.

## Native session operator

The [source SDK](provider-sessions.md) connects independent packages to ordinary
sessions. Run the operator tests and real CLI fixtures before a live test.
The tests use disposable state and scripted agents. They do not prove model
compatibility. Never point the reduced CLI at a real user profile.

```bash
export HGS_TEST_BIN="$HOME/.local/bin/hgs"
export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1
python3 -B -m unittest discover -s scripts/extensions/provider_lab -v
python3 -B -m unittest discover -s examples/extensions -p test_session_documents.py -v
python3 -B -m unittest discover -s examples/foundry -v
python3 -B -m unittest discover -s examples/provider-build -v
python3 -B tests/test_provider_authority.py -v
python3 -B tests/test_provider_result_native.py -v
python3 -B tests/test_provider_session_host.py -v
python3 -B tests/test_provider_workflow.py -v
```

Require Linux, Bubblewrap, a compatible tmux and a C compiler for the full
suite. Record skipped tests separately. To repeat the workflow with the
reduced CLI above use `ZERUS_FIXTURE_TASKS_BIN="$HGS_TEST_BIN" HGS_TEST_BIN="$core"`
on the final command. Only the fixture setup and final read use the full
CLI to create and check an existing project task.

For the [session feed](provider-sessions.md#session-events-and-recovery),
subscribe before the first start. With Tide and Foundry, interrupt a read
and restart the operator. Require the same entries after the last saved
cursor, an explicit gap after retention, and a snapshot of only the
installation's handles. Confirm that a turn ending, an idle observation
and an exit cannot complete a pending request.

Exercise [document sends](provider-sessions.md#assignment-and-reply-documents)
with Stock check and Workshop agenda. Include a 65,536-byte assignment,
multi-byte replies, a wrong worker, a modified digest and a lost delivery
reply. Require one send per request and no document body in terminal input.
Check both computers with a disconnected reader. Record the transport,
which computer hosted each component and whether agents were scripted.

[Foundry](../examples/foundry/README.md) runs alongside Tide. Each
installation uses the local ID `start-1`. Require distinct native UUIDs.
Exercise a plan edit while an older tab is open. From Worker A's
member tab change job 3 to +8. Reject the same offer for the reviewer
and reject replay. The edit alone must leave the effect journal intact.
Stage a second approved
digest and schema with the first send pending. Restart the operator, drain
the original request, then roll back after job 15. Use the
[trusted build fixture](../examples/provider-build/README.md) outside the
worker. Bind the verified receipt to the active generation and program
digest, retain the evidence privately and send only its digest and the
module's nonce via the [operator](provider-sessions.md#display-and-trusted-input).
A changed artifact, mismatched request or stale checkout cannot open the
gate. At the planned handover replace Worker B with Worker C and change
job 18 to +4 from the new member tab. Check the returned values of jobs
3, 17 and 18 (41, 116 and 120). These two edits cancel out in the final
sum of 171. Expect a deliberate wrong calculation and a correction.
Test unexpected loss of a worker separately.

The operator fault tests use real process termination with synthetic
owners and worker effects. A separate disposable link test runs with
`python3 -B scripts/extensions/provider_lab/peer_trial.py --ssh ALIAS` on
an authorized peer. It sends test markers over a separate connection.
It never drops the computer's other SSH connections. A passing marker
trial cannot establish live agent behavior.

In the live test freeze the CLI, desktop, operator and approved modules.
Use separate, newly created folders and explicit accounts. Record start,
native delivery and authenticated result independently. Stop a controller,
reopen it and reconcile the same IDs. Revoke one program, verify that each
owner has closed its inbox and remove its executable. Require another
program to finish work across that removal. Do not copy prompts, control
keys or result tickets into public reports.

## Reversible review of a reported task

The [handover exercise](../examples/team-handover/README.md) tests one
exclusive handoff at a ready report. A Teams-owned hold protects the source
while an isolated reviewer uses an ordinary session and returns a recommendation.
The source checks the exact report before accepting that note. The owner
still decides and the existing Teams writer completes the task. This checks
a review boundary.

## Partial return of a pending queue

The [queue exercise](../examples/team-handover/queue.md) parks five
ordinary pending Tasks, lends a closed graph to a separate scheduler and
kills the controller after the first result. The recovered scheduler uses
two existing target grants, obtains three results and returns the queue.
Require two starts, three distinct sends, verified deliveries, revocation
and removal before handback. Reopen the original store, compare the exact
history of each task, replay both requests and check the next handout.
The first three nodes must be held for the owner. The fourth depends on
one of them and must wait. Only the fifth may be reserved.

This covers a bounded graph without earlier attempts. The original owner
and roster are fixtures. The CLI controls operate on the Teams preview.
Neither a real roster migration, external acceptance of native tasks,
an automatic change of scheduler nor transfer of running attempts is
established by this test.

## An existing queue on the unmodified Workroom module

The [owner's controller](../examples/team-handover/workroom.md) uses
the public Teams preview commands and the existing Workroom page and
session ports. Test from the repository root on Linux with Bubblewrap
and tmux. Point `HGS_TEST_BIN` at the ordinary CLI.

```bash
set -euo pipefail
export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1
python3 -IB -m unittest discover -s examples/team-handover -v
messages=$(mktemp)
trap 'rm -- "$messages"' EXIT
cargo test --locked --bin hgs --no-run --message-format=json > "$messages"
runner=$(python3 -B scripts/ci/check-no-person-fixture.py --cargo-messages "$messages" --print-unit-tests)
python3 -B tests/workroom_handover_fixture.py --test "$runner"
```

The test binary models the owner in a private native store. The reader
consumes native status, queue, journal and task history views from this
store. It must keep an earlier Done intake, preserve its report and
exclude an unrelated project task. Send three of five pending tasks
to a fresh Workroom installation. Verify the second task is returned
once and corrected. Record both positive predecessor approvals before
dispatching the dependent. Require three final reviews, 14 distinct
operations, confirmed revocation, removal and three matching receipts
under native holds. Repeat with a task edit after reservation. Expect
no further admissions and an empty return. Check native restart and
replay, the waiting fourth item and exactly one reservation for the fifth.

The scripted terminals exercise request and response handling. In a live
trial share a disposable folder across both computers, damage one output
before review and independently compare all final files. A successful
trial covers new sessions on an unchanged provider. Transferring existing
members, copying running attempts and replacing the built-in service
remain separate tests.

## Replacing a worker on a running task

The [replacement exercise](../examples/team-handover/replacement.md) starts
a real Tasks attempt in a private team. Kill the selector controller after it
records the choice. Recover the exact command, apply it through the Teams
CLI writer and check its receipt again after reopening the store. Start the
replacement and process two identical reports in order, old worker first.
Only the replacement's report may advance the task. Reclaim a separate
review, record the owner's decision and require a single handout of the hard
dependent task. Verify both tasks reach Done.

The calculators and reviewer use three separate session grants. The test
models the original team members, caller and integration records. It delays
collection of the first answer. A real failure of a team member, migration
of a live roster and continuous external scheduling remain separate tests.

## Return a roster to its original scheduler

Run the [scheduler switch](../examples/team-handover/scheduling.md) on
the ordinary and reduced CLI. Keep two launches, two exact program digests
and one installation. While an answer is still unread, change the next-job
policy and interrupt staging. Recover, choose different work from the same
ready set and roll back with another answer outstanding. Check the original
receipts, worker identities, group and member tabs, expiry and remaining
budget. The final job must need results from both programs.

Separately run the same selector against a private Teams actor. Verify
that a lead can choose a different ready job and member, and then leave
the remaining work to native dispatch. The service remains the only issuer
of handouts. Simulated task observations and terminal receipts cannot
establish a live takeover of a built-in roster. Run the separate
[live lead exercise](../examples/team-handover/scheduling.md#live-acceptance).
This tests reversible placement of unrouted queue tasks through an existing
lead. Keep the independent product test open until the complete deployment
and failure matrix passes.

## Existing sessions and a parked roster

On Linux, set `HGS_TEST_BIN` to an absolute bundled CLI path and
`HGS_TEAMS_PERSON_BIN` to its unit test executable. Run

```bash
export ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1
python3 -B tests/test_provider_roster.py -v
python3 -B tests/test_workroom_roster.py -v
```

The first suite includes sender death and a stopped child, contention,
corrupt state and identity conflicts. The second runs the ordinary park
and return commands against three established scripted sessions. The
private fixture supplies creation, intake and member bindings. Require
refusal before parking and during an active loan, the original sessions
after return, retained person holds and no duplicate deliveries after lost
responses. The [WhiteWh provider](whitewh-qualification.md) uses ordinary
sessions independently of this Workroom transfer adapter.

## Independent provider test

1. Freeze CLI and desktop hashes per computer. Give a separate author only
   published contracts and tools. Install two unrelated providers together
   with overlapping local IDs, different schemas and independent stores.
   Record baseline Tasks and built-in Teams data. Repeat with the Teams
   preview off and on. A build without either built-in is a separate test.
2. Schedule 30 dependent tasks across Linux and macOS with a lead, two
   implementers and a reviewer using both Claude and Codex. Edit a plan,
   return a review, replace a worker, park for a build and verify its
   artifact. Reject a stale tab action and a delayed report.
3. Use a fixed corpus of 100 real changes. Require access to the complete
   change in at least 95 cases. Refuse missing objects and changed heads.
   Record which changes a reviewer actually inspected separately from
   object availability, message delivery and publication.
4. In disposable fixtures interrupt the provider, supervisor, agent and
   transport before reservation, after reservation and after execution
   before receipt. Revoke during a partition. Upgrade with a pending
   request, migrate state, roll back, disable and remove one provider.
5. Require unchanged host hashes and built-in records, no product-specific
   host changes, no duplicate effects and no new admissions after confirmed
   revocation. Verify history across restart and rollback, isolation of
   the surviving provider and a confirmed, refused or visible unknown
   outcome for each request. Preserve a redacted trace of versions, scope,
   request IDs, cursors, decisions and receipts. Report untested cases
   separately. Passing [board routing](team-extension-design.md#run-the-routing-comparison)
   alone leaves this test open.
