# Built-in extensions

Zerus ships trusted built-ins with separate capabilities for desktop
presentation, Activity processing and provider integration. The host owns
permissions and operations. No package loader or external code runs here.

## What a person can change

Open **Settings → Extensions**. All eleven switches default to on. The desktop
waits for its initial settings read before activating the features. If the
read fails, the switches stay unavailable. Sessions and the other reports still work.
Changing a switch affects this client immediately.

| Switch | When turned off | What continues |
| --- | --- | --- |
| Token usage | Removes the Tokens tab and Accounts shortcut. An open report releases its worker and Analytics shows Activity. | Collection, retention, saved labels, Activity, Reliability and Voice reports |
| Media previews in replies | Stops deriving previews from links in agent replies and removes those preview strips. | Message text, ordinary links, attachments, tool results and previously started native reads under the existing media policy |
| Media previews in tool results | Stops scanning loaded tool groups for image paths | Tool output, ordinary links and reply previews |
| Model servers | Hides the page, its rail entry and settings. Releases status polling after the last viewer leaves. | Services, saved configurations and pending commands |
| Machines in Overview | Removes the cards, details and fast metrics subscription | Ordinary session updates, the Machines page and reconnect for unavailable computers |
| Account limits in Overview | Removes the limits panel, dialog and shortcut. Releases the Overview account reader. | Accounts, session rows and other independent account readers |
| Processes tab | Hides the tab, links and running commands menu. Releases the process reader. | The separate Processes preference, background commands and accepted Stop requests |
| Voice and video recording buttons | Hides idle recording shortcuts and stops probing video support | Active recording controls, review, recovery, confirmation and delivery |
| Task links in Activity | Removes the current assignments strip and links on dispatch messages | Message text, task board, assignment and attempt state |
| Image previews in Task View | Removes thumbnails and queued preview requests | Attachment names, explicit Open actions and draft attachments |
| Observed timing in Teams | Closes the phase observations and estimates panel and releases its page | Teams preview policy, phase draft, approval and rework controls |

These settings do not install or remove providers, restart sessions or
change the policy on a connected computer. Use the existing storage
settings to change collection. A disabled feature retains its saved data.

## Client contracts

The [registry](../client/src/extensions/registry.ts) contains stable
extension IDs, presentation slots and translated metadata. Settings and its
search index enumerate that metadata without loading the report. The native
settings key table and the checked browser defaults specify each switch as
`extensions/<id>`. The existing settings store owns persistence, revision
ordering, notifications and rollback on a rejected write.

### Adding a built-in

1. Pick a slot that already supplies the required data. For a new slot,
   describe its input, allowed result and cleanup in the host module.
   Keep identity checks, native commands and their receipts with the host.
2. Register one stable ID, slot, label and hint. Add matching device
   defaults in the [native table](../client/core/src/settings.rs) and
   [browser table](../client/src/store/settings-defaults.json). A new slot
   also needs a [settings group](../client/src/ui/screens/settings/Extensions.tsx).
3. Use `ExtensionFor<...>` to bind the implementation to its slot. Resolve
   preferences before creating a worker, acquiring a subscription or
   requesting a file. Dispose only the resources the contribution acquired.
4. Test disabled startup, replacement during an outstanding read, reactivation
   and failure. For operations that outlive a view, exercise the decision or
   receipt through the real host component while the extension is disabled.

These are compile-time boundaries between trusted modules. A package from
another publisher would need its own permission and isolation model.

### Analytics tab

[`analytics.tokens`](../client/src/ui/usage/tokens.ts) contributes a lazy
tab and a matching Accounts action. Analytics owns scope selection, the
other tabs and the saved visit. The report receives the selected hosts
and optional account context. A disabled link cannot give a future report
a stale account selection. Dismissing a report stops its worker, cancels
local timers and discards late results. Shared read lanes survive individual
visits so reopening cannot bypass the concurrency limit.

### Workspace and Overview

The [workspace contribution](../client/src/extensions/workspace.tsx) owns a
lazy page, rail entry, settings section, search topics and discovery. App
mounts discovery once the preference is known. Rail only renders visible
items. An old list reply cannot reverse a save, deletion or deactivation.
A disabled direct settings link goes to Extensions. A disabled page returns
to Sessions.

Model server cards share a status queue and timers. Closing the last page
removes pending reads from the queue and stops polling. In-flight reads
retain their slots until settlement. Confirmation of a stop or restart
always asks for a fresh list of affected sessions. An accepted start keeps
its native operation ID and outcome polling after the page disappears.

Each [Overview block](../client/src/ui/screens/overview-blocks.ts) mounts
one toolbar and body under one owner. Disabling the block disposes its
selectors, timers and open dialogs. Ordinary session rows and attention
remain mounted. The Machines block alone requests accelerated metrics.
Without it, the refresh action offers account refresh and reconnect as
applicable. The limits block shares the native accounts projection with
Accounts. Screen changes coalesce to the latest destination. The host
acquires that destination before releasing the previous reader, even
when an intermediate page was superseded.

### Session tools and recording

The [Processes tab](../client/src/ui/sessions/process-panel.ts) is available
only with the separate Processes opt-in. The visible session header owns
inventory demand for the count. The open panel owns output demand. Losing
both suspends inventory, archive and output reads. The native hub keeps the
selected identity to settle previously accepted stops. The ordinary rules
for switching session or opting out of the service still apply. The session
status and its background work indicators have independent sources.

The [recording launcher](../client/src/extensions/recording.ts) owns the
video capability probe and idle mode selection. The composer keeps its
voice driver and the same controls through a live recording. It owns
Stop, Cancel, preview, permission recovery, explicit retry, confirmation and
delivery. Changing the switch issues no recording command.

### Tasks and Teams

The [task contributions](../client/src/extensions/tasks.tsx) receive the
projected assignments, the start of an eligible message or a thumbnail URL.
The host checks project and session identity, resolves the reference on
click and drops stale navigation after replacement or deactivation. Task
attempts, the shared project feed and recovery controls remain independent.
Mounted image cards share one automatic read at a time. Removing the last
viewer drops queued work and releases preview pins. An admitted read keeps
its slot until it settles. Opening the attachment explicitly retains a
separate interest in the copy.

The [phase panel slot](../client/src/extensions/teamPhases.tsx) gives its
lazy contributions the team and phase identity and bounded page projections.
Opening Observed timing requests a reader on the existing Teams worker.
Closing releases only that lease. A release response cannot grant a new
lease. Reactivation starts collapsed and a previous page cannot satisfy a
new request. Phase actions and the editor remain mounted separately.
The per-computer Teams preview stays off by default.

### Activity reply processor

[`activity.reply-media`](../client/src/extensions/activity.ts) processes
the projected text of a mounted, non-inherited agent reply. It returns up
to twelve distinct media references using the existing Markdown limits.
The host retains session and file identity, preview eligibility, loading
and rendering. Changes to the text or switch invalidate derived results.
A processor failure leaves the ordinary row visible and logs only the
extension ID once. No processor subscribes to an additional machine stream.

A mounted row gets opaque source and row tokens and a local revision.
Tokens change across source transitions. Row keys, which can contain user
text, remain private to the host. A row leaving the window says nothing
about deletion from the underlying history.

### Loaded Activity history

[`activity.tool-media`](../client/src/extensions/activityHistory.ts)
receives pages of up to eight eligible results from one mounted tool
group. The host skips web results and inherited paths before reading
output. A path from a parent session must never be resolved in the
fork's working folder. The processor sees only the tool name, detail,
opaque identity and local coverage. It has no journal or file handle.

Each group admits up to 24 events, 131,072 UTF-16 code units and four
distinct images. A shared queue admits 64 groups. Each frame processes
at most four pages, one per group, checking a soft 4 ms budget between
pages. Coverage records excerpts, event, text and output limits,
overload and failure. Overloaded groups can try again on a new revision
or mount. The processor checks the current grant and projection before
publishing. Disabling it cancels queued work and removes stale results.
These limits apply to the existing projection. They imply no access to
older pages, additional machine subscriptions or session-wide completeness.

### Background processing on the owner

The existing [public search index](../crates/content-search/src/consumer.rs)
consumes a typed public message under an owner-issued record allowance,
deadline and cancellation flag. The [worker](../src/state/search_index.rs)
keeps source identity checks, file and byte limits, transactions and input
cursors. A paused delivery retains the input position. The next slice can
resume compatible v1 part receipts. A complete delivery acknowledges that
message only. Coverage remains a separate source-level decision.

The [Activity journal reader](../src/state/search_index/activity.rs)
uses ordered sequence seeks for the current conversation and up to 32
confirmed predecessors retained by Clear. It merges bounded keys before
loading bodies. A read transaction ends before the index consumer runs.
The interactive owner budget covers up to 128 records, 4 MiB and 250 ms
across a slice. Oversized or malformed journal records and gaps at the
saved position make coverage incomplete.

An auxiliary checkpoint binds the journal file, source, conversation set
and acknowledged sequence without changing the v1 cursor format. Missing
or incompatible checkpoints require bounded replay. Before publishing
journal hits, the worker verifies the selected rows against the retained
source in a batch. A saved search hit alone cannot establish that the
original message still exists. Other history sources retain their own
verification rules.

An older worker can finish indexing an archive without writing this
checkpoint. A search that finds such a hit schedules catch-up for the
affected source and reports partial coverage until it can verify the hit.
Temporary SQLite contention leaves the input queued. The
[isolated CLI tests](../tests/test_search_index.py) cover a locked writer,
WAL snapshots, mixed-version catch-up and 50,000 interleaved rows across
10,000 synthetic session names. This exercises the local journal path.
Network fan-out and a sustained multi-computer workload still need separate
qualification.

The existing worker runs on demand, independently of mounted rows. It
creates no permanent live subscription. Untrusted processors, a general
background event feed and automated actions remain out of scope.

## Provider contracts on the owning computer

The [model catalog registry](../src/state/effort/providers/mod.rs) selects
an exact provider ID for Claude, Codex or Kimi. The session layer resolves
the native or managed profile and applies existing model server bindings.
The catalog reader receives a profile directory and returns model options
plus provider-specific availability when applicable. It can also resolve
effort choices for a current model absent from a picker.

The CLI keeps the existing provider names, wire fields, limits and native
selection checks. Registering a model source grants no launch, delivery,
Fork, Resume or account-switch operation. The directory is a narrow input
to a trusted Rust module, not a filesystem sandbox. The client cannot
disable a provider that an active session depends on.

### Protocol and public history

[Provider identities](../src/providers.rs) are shared by independent
capability tables. The [ACP adapters](../src/cursor/adapters.rs) resolve
the selected native profile separately from the verified executable
dialect. A Cursor installation can upgrade to the unified Grok CLI.
Resume retains the selected account. A bounded verification of version,
root help and transport help precedes ACP command construction. Unknown
dialects retain the terminal fallback. The host still owns credentials
policy, native processes, question identity, delivery and receipts.

[Public history decoders](../src/state/search/history.rs) cover Claude,
Hermes, Codex, Kimi, Qwen and Antigravity. Each receives one parsed event
and returns a typed public-message candidate. The host selects the
transcript, rejects private scaffolding, clips text and applies native
identity and phase rules. Registering a decoder confers no transport,
model selection or filesystem capability.

## Migration boundaries

The next steps under engineering epic `zerus-vs17t` build on these
internal contracts.

| Next area | Boundary to establish | Evidence required |
| --- | --- | --- |
| Additional providers | Move the remaining provider families behind independent capabilities | Mixed-version and live upgrade tests for each dialect |
| General Activity processing | Owner-issued paged history and background outcomes beyond the current search worker | Explicit gap and retention behavior across restarts, load tests on a real fleet |
| External catalog | Publish stable data contributions with separate trust and update controls | Review, compatibility, revocation and rollback tests before enabling downloads |

For each migration compare the default configuration, disabled startup,
live changes and reactivation. Verify resource release, old client behavior
and the absence of unexpected reads. Keep mandatory actions and their
receipts under native control throughout.
