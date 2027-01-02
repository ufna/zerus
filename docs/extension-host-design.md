# The extension host and the Tasks migration

The [independent provider test](extension-provider-qualification.md#independent-provider-test)
asks whether two unrelated team products can ship on one unchanged host.
The [routing comparison](team-extension-design.md) measures a package
workflow against native review rules. Independent replacement remains open.

Keep the current resident grants stable while testing the
[operation map](extension-provider-qualification.md). Additional recipient
slots or workflow-specific permissions would leave basic composition
unproven. In particular a resident cannot combine starting an agent and
receiving a reply. The [offline trust trial](extension-provider-lab.md)
exercises opaque targets, durable results, revocation and two independent
providers. It adds no rights to installed services. Prove isolation,
identity, recovery and the remote protocol before expanding live access.

## Keep product rules outside the host

Treat the host as the owner of access and execution. Give modules the
information and placement they need to make their own decisions. A new
team product can choose its own tasks, reviews and scheduler. Keep the
existing Tasks writer private. Exposing its business rules as a public
API would couple every new provider to the built-in product.

The compiled [desktop registry](../client/src/extensions/registry.ts) and
the public [data contract](../crates/extension-contract/src/contracts.rs)
serve different audiences. A compiled placement alone gives an external
author no way to use it. Existing board templates and resident grants stay
compatible. Freeze new workflow-specific variants. In particular, avoid
new grants for a third recipient or for a specific order of operations.

Use three questions when evaluating a proposed integration.

| Question | Zerus owns | Extension owns |
| --- | --- | --- |
| What can it see? | Reviewed scope, opaque targets, bounded redacted snapshots and changes, cursor and gap handling | Interpretation, counters, product state, scheduling and retries after a known refusal |
| Where can it appear? | Registered placements, safe rendering and routing a command to the current installation, selection and view revision | Page, tab or card content, labels and what a command means |
| What can it change? | Admission, authority, durable request and outcome, interruption and revocation | When to propose an operation, how to handle its result and what happens next |

Placement grants no data access. Receiving a command grants no authority to
act on a session. A new native effect still needs its own narrow operation.
Do not expose an unrestricted shell, store or internal event bus. Provider
adapters that own process supervision or credentials remain trusted native
components until those responsibilities have a tested boundary.

### Test a host change with two independent modules

Describe the missing capability before changing Zerus. Demonstrate two
unrelated consumers on one unchanged host. Keep their IDs and event
choices out of the renderer. Exercise stale commands, revocation and
the absence of either module. A second example that requires another
special case in the host means the boundary still needs work.

Check the delivered files as well as the protocol. The
[desktop operator](../client/src-tauri/src/local_provider.rs) stages the
installed runtime in a private directory. It shares request validation and
checkpoint handling with the offline simulator. The simulator, preview
listener and example programs stay outside that directory. The webview
[build test](../client/src/extensions/workflows.build.test.ts) checks both
desktop variants, including lazy chunks. Data catalog examples stay available.

The [WhiteWh kit](../tests/test_whitewh_kit.py) includes the private display
socket for its source console. The [Foundry companion](../examples/foundry/export_kit.py)
uses the local journal directly. Both kits run without the simulator.
Review the new kit digest before connecting a changed companion.

[Session widgets](extensions.md#session-widgets) exercise this rule.
[Tool outcomes](../client/src/extensions/examples/tool-outcomes-widget.json)
defines its own failure rate. [Message mix](../client/src/extensions/examples/message-mix-widget.json)
counts prompts and replies. The host checks a bounded, typed descriptor,
supplies one histogram and offers a local view transition. Both modules
name their contribution `toggle`. The [session test](../client/src/ui/sessions/SessionDetail.render.test.ts)
exercises the same action from a card, tab and menu, then changes the
selection, view, sample and installation. The existing Inspector 1.3
[percentage display](../client/src/extensions/legacyToolOutcomes.ts)
remains a compatibility path with its original permission.

This proves only local data composition. A widget cannot run code,
subscribe to raw events or launch an agent. The [process trial](../examples/relay/README.md) connects two private
stores to the same host renderer. Its commands bind activation, surface,
selection, exact view and revision. Code running in this trial has no
native effect port from the UI. The [owner inbox](provider-results.md)
can receive a result without an agent acting as a waiter. A trusted
operator proposes actions. The executing computer checks its own
[revocable approval](provider-sessions.md#owner-protocol) and records each admission. The
[session/1 experiment](provider-sessions.md) uses that boundary to test
independent modules through ordinary launches and guarded sends. A module
defines the prompt, owns its tasks and interprets the number it receives.
The host must never parse a role, stage, attempt or package-specific ID.

The [Sessions list](../client/src/ui/sessions/session-groups.ts) accepts
ordered groups through a single presentation interface. The
[Teams contribution](../client/src/extensions/agentTeamGroups.ts) owns
roster matching, role order, waiting captions, progress and tab routing.
The [session operator](provider-sessions.md#session-groups) supplies a
bounded data projection for independent providers. Only trusted desktop
code renders a strip or chooses its destination. An optional
[member tab](provider-sessions.md#member-tabs) returns the provider's own
handle through the existing view and command contract. The provider owns
the editable fields, allowed values and decisions about work already
issued. No task writer or new session permission crosses this boundary.
The built-in team editor, task ownership, durable records and execution
policy still need their own integration work.

[Foundry](../examples/foundry/README.md) combines the page and tab contract
with that same session installation. Display commands and operator inputs
journal a local decision. Only a scheduled step can request an effect.
The package decides when to pause and what evidence to require. A trusted
[companion](../examples/provider-build/README.md) verifies a disposable
checkout and its compiled artifact. Git, compiler policy and the meaning
of an approval remain outside the operator. [Updates](../scripts/extensions/provider_lab/updates.md)
move compatible private state and preserve the original admission and
receipt for every outstanding operation.

[Workroom](../examples/workroom/README.md) exercises the installed path.
The desktop binds the exact program to ordered Codex or Claude launch
slots. Each slot names a computer and can pin an account. Each computer
pins its own working folder. The guest sees opaque targets and decides
what their positions mean. Its page uses ordinary graph, form and action
descriptors. The desktop background loop calls the ordinary session
operator. The file implements scheduling, dependency edits,
review and correction. The same display port presents tools with no
session access. The native Teams planner and task store are independent
of both installations.

### Boundary check for changing schedulers

The [scheduler switch](../examples/team-handover/scheduling.md) exercises
two scheduling policies on one installation. The same second policy can
also advise a native lead through a list of opaque choices. Keep the graph,
valid choices, checkpoint reconciliation and order of operations in the
product. The host can validate one admission and its exact receipt. It
cannot determine whether another request ID describes the same business
task. The module must preserve that identity across both transitions.

Three limits still matter for replacement.

* [Teams service selection](../src/desktop/team_extension.rs) is a static
  binding. The native service owns custody and handout admission. A new
  scheduling policy needs no additional exception to caller verification.
* The [client registry](../client/src/extensions/registry.ts) still names
  bundled products. Use existing page, group and tab descriptors to prove
  placement independently before adding another built-in slot.
* The retired [planner format](extension-team-engine.md) includes roles
  and ordering rules for old records. Keep compatibility reads separate
  from new provider behavior.

For an existing built-in team, keep the [placement tool](../examples/team-handover/scheduling.md#place-work-through-the-current-lead)
on the lead side. The selector only ranks positions. The bundled Teams
command checks the acting session, revision and complete route receipt.
No plugin can infer delivery or acceptance from that receipt. The general
session host has no team, node, pipeline or handout operations. A separate
team product owns its own roster and records from the start.

[Workroom handover](../examples/team-handover/workroom.md) lets a team
owner lend selected pending work to an independent product. The adapter
lives beside the examples. It understands both products and translates
their node IDs, instructions and receipts. Only the trusted controller
sees the source history. The Workroom module, session host and desktop
use their existing contracts. The original team keeps its members and
holds returned work for the owner.

## Ownership today

| Owner | Production code and limits |
| --- | --- |
| Host | [Caller evidence](../src/caller/ancestry.rs), [bounded environment reads](../src/caller/environment.rs), session and computer identity, transport, permission checks, confirmation, process custody, quotas, cancellation and durable action receipts. The refusal-only check cannot grant person authority. It runs locally before SSH forwarding even when the peer has other extensions. |
| Bundled Tasks | [CLI entry](../extensions/tasks/cli/mod.rs), [subscription worker](../extensions/tasks/cli/watch.rs), [board policy](../extensions/tasks/board/src/lib.rs) and [desktop contributions](../client/src/extensions/taskWorkspace.tsx). Owns project tasks, commands, workflow rules, projection, reports and task control. Required while native consumers depend on it. No preference or diagnostic flag may strand work. |
| Agent Teams | Plans, roles, handouts, [member availability](../extensions/agent-teams/actor), scheduling and an [integration with Tasks](../extensions/agent-teams/tasks). The board receives optional menu and drop actions. Agent Teams has no authority over another product's records. |
| Retired package planner | [Historical plan decoder](../extensions/team-planner) validates stored data. The [compatibility path](extension-team-engine.md) reads plans, stored observations and receipts, exports history and checks previously admitted transfers. Ordinary board jobs remain separate. |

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
registration only in isolated test commands. The separate
[build qualification](extension-provider-qualification.md#what-survives-removal-of-the-two-implementations)
omits both products from a CLI and packaged desktop. Account inspection and
pinned launch identity are host facts. Only the optional consumers construct
a planner account, follow a team member or prepare a task delivery.

The [passive handover test](extension-provider-qualification.md#passive-service-handover)
keeps the service identity, lifetime, status subscription and replacement
protocol in the host. A compatibility reader can decline a store with
unfinished work. It cannot consume that work or synthesize a receipt.
A worker that still owns resources delays the full service's revoked
status even if the visible components have stopped. Active migration
still requires an explicit owner for every outstanding operation.

The [background handover](extension-provider-qualification.md#background-handover-with-an-independent-provider)
reuses the presence writer and local fleet supervisor. The reduced actor
never acquires the desktop effect writer. Task import, workflow state,
build verification and conditional Git publication belong to the separate
provider tools. Service replacement cannot grant repository access.

### Remaining static edges

* The full build still knows the task topic and frames, desktop message and start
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
offline projection. An optional ordered set adds up to three read-only runs.
A restart or review gap produces a fresh snapshot. Each
installation has one current view and at most one proposal. The worker
coalesces samples and waits for an invocation to finish before admitting
another. The registry, state, timer, pending review and admission journal
use a separate SQLite store. The desktop database schema is unchanged.

A distinct extension principal checks the approved text and destination
under the installation lease. Only the installed desktop can confirm a
proposal. The ordinary input writer checks the exact run, readiness and
queue again. An uncertain original cannot be resent. No guest operation
can supply a CLI command or use person-only task actions or an
owner-approved question route. The guest cannot read the fleet, run a native helper,
or access the bundled Tasks or Teams modules.

[The service trial](../tests/test_resident_service.py) uses a scripted
Codex with a real desktop background runtime. It can run a second, unrelated
observer on the same CLI. The terminal fixture and the native dialog tests
exercise separate boundaries. The [load trial](../tests/test_resident_load.py)
uses 20,000 saved sessions and one or two live fixtures. Full product replacement,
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

### Shared session evidence

The [local catalog reader](../src/desktop/session_observation.rs) selects
one run by generation and key from the active, complete snapshot of the
requested computer and service epoch. It checks the payload against the
durable launch binding, including the current name, agent, run, conversation
and session ID when present. Only a fresh catalog row can use a null
conversation for an empty binding. Legacy run-only members have a narrower
check covering their run and agent. A mismatched row grants no availability.
The [Teams policy](../extensions/agent-teams/actor/availability.rs) resolves
member handles, decides which counts matter and asks for native proof before
the first message. It repeats the observation at final admission.

The [shared evidence checks](../src/state/session_ops.rs) have two consumers.
The linked Teams adapter uses the Tasks reservation and the local input
writer. A Linux resident uses its separate installation lease, native
approval and pinned process. It observes one authorized target through its
own bounded reader. Only the redacted status reaches the guest. The raw
catalog row, terminal writer and Tasks authority stay private.

One input attempt can yield a confirmed receipt, a live refusal before input
or an unknown outcome. Reconciliation checks the original name, run,
conversation, first-message flag, request UUID and payload digest. A
submitted status combined with uncertain delivery is conflicting evidence.
An unresolved attempt stays unresolved until the original proof is available.
Never paste again to find out. A resident additionally requires the original
extension session, origin, reviewed text and terminal transport. Hosted
DeepSeek deliveries retain their own ledger. No receipt format changes.

The [process restart tests](../extensions/agent-teams/tasks/delivery/tests/processes.rs)
interrupt the writer at reservation, receipt and settlement. The
[terminal test](../tests/test_tasks.py) changes one receipt field at a time
and counts actual pastes during repeat and recovery. These are internal
operations.

### Checkout and launch recovery

The [linked launch policy](../extensions/agent-teams/actor/launch/member.rs)
selects the member, account, model, effort and parent. It owns the decision
to wait, bind or ask for help after a lost reply. The host checks the
original child admission and holds filesystem evidence through spawn. No
Git command runs inside the final spawn check.

The [directory identity](../src/state/live_checkout.rs) is shared by
managed checkout creation and the native launch adapter on Linux and macOS.
New ownership pairs retain the directory object. A status read preserves the
original creation result and reports a resource error if the directory no
longer matches. Old receipts remain readable without inventing an identity.
Cleanup retains its existing evidence for missing folders.

A Teams launch additionally records the directory in its own immutable
ledger. Trust, initial start and session binding require that evidence.
A stopped member edit must preserve the previous object. The initial start
checks the planned branch. Later work can change branches. A start marker
that names a session ID cannot resolve to a different session through a
reused label. After a lost reply the service only observes that launch ID.
It never acquires another spawn permit from the journal.

The [Session Starter guest](../examples/session-starter) exercises a narrow
creation grant without linking either product. It supplies a purpose only
on an explicit action. The resident host binds the source run, account and
live working directory, reserves a separate launch ID and uses the existing
original-child runner and launch reader. Only the desktop can authorize a
single blank session. Recovery observes that ID without another spawn.
A second [reviewed operation](resident-services.md#follow-the-created-conversation)
can move the single observation to the exact original run of that creation.
The guest receives a status event, never a session handle. The transfer
removes both effect grants. No guest can request an arbitrary target.
The [worktree placement option](resident-services.md#start-in-a-separate-worktree)
uses the same guest and start intent. The installation selects a generated
sibling. One native decision covers checkout and launch. The host checks
the original reservation and installation lease at every owned Git step,
then holds the owner records, directory, links and new ref through spawn.
Only the original helper executes these operations. Recovery reads both
receipts and cannot repeat either operation. The extension cannot pick a
folder or branch, remove files or transfer ownership.

The [Code review guest](../examples/review-service) combines these operations
with a separate one-message grant. After a confirmed transfer and a new idle
action, the guest can propose its assignment through the existing send
intent. The active link owns one opportunity and preserves the creation
receipt after settlement. No task, reviewer role, scheduling decision or
retry policy enters the host.

The [Turn control guest](../examples/turn-control) independently proposes
interrupting the original local run. A positive observation, explicit
action and separate native review bind the proposal to the same working
turn. The guest receives neither a process handle nor a terminal command.
The host retains the exact turn marker and submission receipt. Independent
folder leases still need qualification.

### Test cooperation before expanding control

[Relay desk](../examples/relay-desk) tests two local runs with one possible
message recipient. The guest owns the roles, handoff, retry policy and
review decision. The host samples statuses and checks the scope and the
approved message. A terminal receipt proves submission only. The operator
still inspects the work and records the outcome. A CLI action alone gives
no proof of which session produced a result.

[Review loop](../examples/review-loop) replaces the operator's verdict with
one numeric reply from the original recipient. A journal entry binds the
reviewed request, installation generation, digest and original process
launch. The host commits the code with the resulting guest state. Only
the guest knows which codes mean approval or a request for changes. The
operator still relays feedback to the producer, checks the revised work
and confirms the next message.

[Revision desk](../examples/revision-desk) tests two separately granted
local recipients. The installation pins both original agent processes and
supervisors. Each action selects a slot and needs its own native decision.
A read-only observer can never fill either slot. The guest asks for a
review of a [text snapshot](resident-services.md#send-a-text-snapshot).
It selects one reply value that requires a
[comparison](resident-services.md#compare-a-reply-with-the-sent-copy).
The host records that value privately until the operator confirms a
second selection. Equality releases the answer. A difference delivers
event 9 instead. Only the guest interprets these events. It may ask for
another review, request changes from the other participant or show the
decision for the sent copy. Feedback and readiness take the normal path.

The two-folder trial changes a total from 60 to 61 before the reply.
A new review is required for 61. After that match the producer changes
the total to 62 and the second selection disappears. A person can
[save the matched text](resident-services.md#save-a-matching-copy) to
a new name. An independent consumer checks the bytes it uses against
the receipt digest. It accepts 61 and rejects 62. The host gives the
guest no filesystem access, result path or extra event.

This proves local publication when the destination must be absent.
An external consumer trial on Linux and macOS used disposable bare Git
repositories. It checked the candidate blob against the receipt and
used `git update-ref <ref> <candidate> <expected-old>`. A competing tip
survived. Reading the tip resolved a lost success response in the absence
of further changes. This tests one blob in a synthetic tree. A blob
digest alone cannot approve a tree, a commit or a merge. A different tip
after a lost response can still mean unknown.

The [Revision desk companion](../examples/revision-desk/git-review.md)
consumes the same text channel for one small, complete change. It reads
raw Git objects and binds a single child commit, tree, base tip, branch,
repository identity, message and every changed regular file. It refuses
unsupported or oversize changes. The host offers one general read,
[`verify-match`](resident-services.md#check-a-match-from-an-independent-tool),
so tools can recheck private evidence without receiving text. A list
projection cannot detect a missing terminal receipt.

For larger changes the [reference variant](../examples/revision-desk/git-review.md#local-git-reference)
uses the same host contract. It sends a repository fingerprint and pinned
Git identities. The reviewer independently checks local object availability
and inspects the exact change. A successful availability check says nothing
about the reviewer's work. First-parent comparisons of merges are read-only.
There is no general attachment store or new grant.

The operator can separately run the trusted companion to create one
absent result ref if the base still matches. This uses the operator's Git
access. It gives the guest no repository access. The evidence read and
external Git command cannot be atomic with revocation. Keep autonomous
publication out of this path. Before any host-managed repository effect,
require a separate native confirmation, revocable admission, destination
identity and recovery after a lost response. Keep roles, code meanings,
retry limits, task state and choice of the next participant in providers.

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
| Linux trial | Observe a set | `session.observe.set/1` adds up to three read-only runs within a total of four. It never grants delivery. |
| Linux trial | Include text selected by a person | [`session.send.text.review/1`](resident-services.md#send-a-text-snapshot) requires reply. It carries one bounded UTF-8 copy in the confirmed send. No guest file access. |
| Linux trial | Compare before releasing one reply value | [`session.reply.compare/1`](resident-services.md#compare-a-reply-with-the-sent-copy) requires text snapshots. The guest selects the code. A difference replaces that reply with event 9. |
| Linux trial | Select one destination | [`session.send.secondary.review/1`](resident-services.md#choose-between-two-recipients) adds a separate second recipient. Both launches must remain current. |
| Linux trial | Receive a result | [`session.reply/1`](resident-services.md#receive-one-reply-to-a-reviewed-message) binds one code to a submitted request and the original local agent process tree. |
| Trial | Send a message | Native review of exact destination and bytes, fresh target verification and durable request ID. A missing receipt is unknown. Reconcile against the original without resending. |
| Linux trial | Start a session | `session.start.review/1` permits a reviewed blank local Codex in the source folder and account. The host shows the observed session name or an unresolved outcome. |
| Linux trial | Separate checkout | `session.worktree.review/1` requires start and binds every proposal to the source commit and generated sibling. Revocation keeps both folder and branch. |
| Linux trial | Follow a creation | `session.follow.review/1` requires a separate native decision, original launch allocation and confirmed conversation. One-way, status only by default. |
| Linux trial | Propose one message after the switch | `session.follow.message.review/1` requires follow. The switch discloses this option. A separate native decision binds the text and exact recipient. Every outcome consumes the opportunity. |
| Linux trial | Interrupt a turn | `session.interrupt.review/1` permits one reviewed Escape per eligible turn per installation. Record submission and later status separately. Never infer that its processes have exited. |
| Later | Use a working folder | Explicit lease bound to verified checkout ownership and lifetime. Release does not imply removal. Keep drafts and existing worktree protections. |

## Delivery order and exit conditions

1. **Bundled extraction.** Test the current CLI and board, legacy help and
   hooks, first window and next page, stale menu targets and omitted Team
   contributions. Run domain tests outside the host. Include both source
   trees in installation and checks of privileged call sites.
2. **Independent scheduler.** Run the [provider test](extension-provider-qualification.md)
   first against simulated hosts. Use a provider with its own records, prove
   that start, observation and explicit results compose across computers,
   then test an interrupted grant, restart and rollback. Resolve execution
   trust and authority before adapting any part to a live session.
3. **Independent writers.** Move the Team integration behind a transaction
   owned by Tasks. Test unmarked, live, foreign, malformed and returned keys.
   Exercise pending cutover with an older peer, restart, reassignment and a
   late pinned report. Verify the seal and distinguish legacy, history-only
   and accepted effects. Never move a successor attempt.
4. **Retired the duplicate planner.** Schema 5 fences the old desktop.
   [History and export](extension-team-engine.md) preserve previous decisions.
   The host no longer creates assignments, sends work or shares updates
   from a package plan. Pending board jobs keep their existing settlement path.
5. **Move native Teams.** Use only proven host operations. Prove recovery,
   remote failure handling and process custody on Linux and macOS. Leave
   decisions about nodes, retries, assignment and jobs in the provider.
6. **Independent release.** Install, update, disable, roll back and remove
   the second product alongside both built-ins without changing host hashes.
   Repeat the build qualification after each boundary change. Exercise the
   remaining service and replica cutovers before a distribution switch. Refuse unavailable
   commands explicitly without fallback or data loss. Record grants, limits,
   platform qualification and an independent author transcript.
