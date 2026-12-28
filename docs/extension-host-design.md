# The extension host and the Tasks migration

The release test is whether two unrelated team products can ship on one
unchanged host. The five successful [routing comparisons](team-extension-design.md)
measure configuration of one planner. Independent replacement remains open.

## Ownership today

| Owner | Production code and limits |
| --- | --- |
| Host | [Caller evidence](../src/caller/ancestry.rs), [bounded environment reads](../src/caller/environment.rs), session and computer identity, transport, permission checks, confirmation, process custody, quotas, cancellation and durable action receipts. The refusal-only check cannot grant person authority. It runs locally before SSH forwarding even when the peer has other extensions. |
| Bundled Tasks | [CLI entry](../extensions/tasks/cli/mod.rs), [subscription worker](../extensions/tasks/cli/watch.rs), [board policy](../extensions/tasks/board/src/lib.rs) and [desktop contributions](../client/src/extensions/taskWorkspace.tsx). Owns project tasks, commands, workflow rules, projection, reports and task control. Required while native consumers depend on it. No preference or diagnostic flag may strand work. |
| Agent Teams | Plans, roles, handouts, scheduling and an [integration with Tasks](../extensions/agent-teams/tasks). The board receives optional menu and drop actions. Agent Teams has no authority over another product's records. |
| Legacy package planner | [Frozen compatibility implementation](../extensions/team-planner) owns its state machine, roles, order and assignment deltas. Tauri still owns the transaction, authorization and receipts. The fixed four views, team.engine/1, jobs, handoff and team.result/1 are legacy formats. No new scheduler should depend on them. |

The CLI binds a single trusted Tasks module at build time. Its command,
literal discovery lines for mobile, control marker, agent guide, session
context, original full listing, indexed page and watch window travel together.
The desktop loads the registered Tasks workspace with a matching client
library. These surfaces do not establish a public plugin ABI. The two
independent Rust libraries are ordinary build dependencies. No external
native code loads into the desktop.

### Who can change a task

The [composition root](../src/task_integrations.rs) registers the trusted
[Teams adapter](../extensions/agent-teams/tasks/policy/mod.rs) with the
[Tasks writer](../extensions/tasks/cli/assignments.rs). Both are still
compiled in the same private scope. The assignment interface is internal
to the bundled products. Independent providers own their own records and
cannot request access to a project writer.

* Tasks checks the exact document on load and again after any gap in writer
  ownership. An ordinary task needs no Teams caller proof. A stored team key,
  malformed marker or retained review link requires a registered policy for
  changes. An absent policy refuses team intake and service commands. The
  preview switch leaves the adapter registered, preserving the existing
  rules for dormant local tasks and foreign keys.
* Teams decides who can act, proves the queue binding and retains any
  admission through the write. Tasks binds each assignment write to one
  project and UUID on the existing project store or attempt admission.
  Returned keys use that same writer. Never acquire a second project lock.
* The [native adapter](../extensions/agent-teams/tasks/intake.rs) keeps the
  original confirmation and the inverse of its binding. A successful
  reservation is required before creating or saving a task. A known refusal
  can restore a saved binding. A receipt describes only a persisted revision.
  An uncertain commit never authorizes another delivery.
* The mobile endpoint rechecks for an assignment on the admitted document
  before applying a target change. It keeps the entire draft if release
  requires the desktop. Offline cancellation rechecks caller and ownership
  after the remote attempt, before the local save.

The [mixed-writer test](../tests/test_task_cutover_boundary.py) starts from
a schema 1 document and emulates an older peer's advertised capabilities.
It verifies the pending copies, the original preparation after restart,
the seal on both computers and a late report after reassignment. The
[policy tests](../extensions/agent-teams/tasks/policy/tests.rs) omit the
registration only in isolated test commands. Removing the bundled code
from the build remains a separate release test.

### Remaining static edges

* The host still knows the task topic and frames, desktop message and start
  controls, idle technical-review worker, Advisor reservations and hook
  delivery. Tasks should own technical review, Advisor policy and the
  content of hooks. The host should own scheduling, delivery, authenticated
  caller context and the exact reservation lifetime. The task form, linked
  Activity and native team pages still share stores and wire types.
* The swarm fence, replica documents, phone synchronization and older
  clients depend on the current schema. Keep the stable hgs task spelling,
  references, store identity, Loro documents, lock order, attachment grants,
  cursors, pending originals and attempt receipts. Only the replica library
  accesses Loro. Keep the original data on disk through disable and rollback.

## Independent proof before a wider SDK

The [service lab](extension-service-lab.md) implements the synthetic part
of step 2. Run the [author example](../examples/shift-service) against a
frozen Linux CLI. The guest owns the two tasks, attempts, stage runs,
dependencies, retry rule and views. A separate local database holds
private bytes, the pending operation and a synthetic recipient's inbox.
There is no dependency from this path to either bundled product. The
host-rendered views are available in a development entry only.

The [resident preview](resident-services.md) runs the same guest in the Linux
background service. The CLI and desktop can install and display a module
without a host rebuild. One local Codex run supplies a sampled idle, busy or
offline projection. A restart or review gap produces a fresh snapshot. Each
installation has one current view and at most one proposal. The worker
coalesces samples and waits for an invocation to finish before admitting
another. The registry, state, timer, pending review and admission journal
use a separate SQLite store. The desktop database schema is unchanged.

A distinct extension principal checks the approved text and destination
under the installation lease. Only the installed desktop can confirm a
proposal. The ordinary input writer checks the exact run, readiness and
queue again. An uncertain original cannot be resent. No guest operation
routes through CLI commands, a person's authority, or an owner-approved
question route. The guest cannot read the fleet, run a native helper,
or access the bundled Tasks or Teams modules.

[The service trial](../tests/test_resident_service.py) uses a scripted
Codex with a real desktop background runtime. It can run a second, unrelated
observer on the same CLI. The terminal fixture and the native dialog tests
exercise separate boundaries. The [load trial](../tests/test_resident_load.py)
uses 20,000 saved sessions and one live fixture. Full product replacement,
a public installation channel and operational testing on macOS remain open.

Use short Wasm invocations supervised by the native background service.
Each invocation receives a bounded event and private state and returns a
bounded proposed state change, next wake-up, view and optional intent.
The host validates the output, persists state and the pending intent under
one installation generation and delivers admitted effects separately.
Resume with the persisted receipt. Never rerun an uncertain effect. Reject
stale generations, ungranted operations, large output, excessive fuel,
concurrent wakes for one generation and unsupported confinement. Close
inherited descriptors and deny ambient files, credentials, shell, processes
and network. The existing one-shot metric runner has no such service
authority. Do not extend its two-count ABI with task types.

Use host-rendered descriptors for the first page, rows, form and tab. A
provider owns content, arrangement, interactions and semantics. A renderer
cannot mint a grant or choose the native target by path. Arbitrary scripts,
custom canvases and a full graphical designer remain outside this trial.
Require cursor recovery, a fresh snapshot after a gap, backpressure and
bounded off-thread I/O at 20,000 sessions. A failed trial must identify
the missing primitive before adding a new widget or method.

### Operations to prove

These constraints apply to future live permissions. Scope every grant
to the installed publisher, package digest, generation, computer, project
and operation. Bind opaque handles at issue and recheck at use. Version
each consumed interface by major and minimum minor independently of the
application release. Avoid a general service broker until two independent
clients demonstrate a shared need.

| Order | Request | Admission and evidence |
| --- | --- | --- |
| Trial | Observe a session | Explicit read scope, selected conversation and run, redacted state, cursor and gap signal. No transcript by default. |
| Trial | Send a message | Native review of exact destination and bytes, fresh target verification and durable request ID. A missing receipt is unknown. Reconcile against the original without resending. |
| Later | Start a session | Separate creation grant and confirmation of account, folder and launch options. Pin launch ID, return the actual session reference or an unresolved launch. |
| Later | Stop a turn | Separate confirmation for that run and turn. Record acknowledgement and observed exit separately. Never infer that its processes have exited. |
| Later | Use a working folder | Explicit lease bound to verified checkout ownership and lifetime. Release does not imply removal. Keep drafts and existing worktree protections. |

## Delivery order and exit conditions

1. **Bundled extraction.** Test the current CLI and board, legacy help and
   hooks, first window and next page, stale menu targets and omitted Team
   contributions. Run domain tests outside the host. Include both source
   trees in installation and checks of privileged call sites.
2. **Independent scheduler.** Run the Linux proof above before any additional
   Tasks or Teams capability. Include crash, timeout, cancellation and grant
   revocation. Test with synthetic data before real sessions.
3. **Independent writers.** Move the Team integration behind a transaction
   owned by Tasks. Test unmarked, live, foreign, malformed and returned keys.
   Exercise pending cutover with an older peer, restart, reassignment and a
   late pinned report. Verify the seal and distinguish legacy, history-only
   and accepted effects. Never move a successor attempt.
4. **Retire the duplicate planner.** Inventory existing Dev and Nightly
   installations. Supply export and read-only history. Drain or fence pending
   jobs, handoffs and shares. Preserve receipts across rollback. Then remove
   new authoring, scheduling and bridge paths with their UI. Keep ordinary
   boards separate. Never infer an empty installation from missing evidence.
5. **Move native Teams.** Use only proven host operations. Prove recovery,
   remote failure handling and process custody on Linux and macOS. Leave
   decisions about nodes, retries, assignment and jobs in the provider.
6. **Independent release.** Install, update, disable, roll back and remove
   the second product alongside both built-ins without changing host hashes.
   Separately test a build without either built-in once static consumers are
   gone. Omit their help, hooks and capabilities together. Refuse unavailable
   commands explicitly without fallback or data loss. Record grants, limits,
   platform qualification and an independent author transcript.
