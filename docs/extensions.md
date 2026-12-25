# Built-in extensions

Zerus ships trusted built-ins with separate capabilities for desktop
presentation, Activity processing and provider integration. The host owns
permissions and operations. No package loader or external code runs here.

## What a person can change

Open **Settings → Extensions**. All six switches default to on. The desktop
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
| Session tools, Tasks and Teams | Split optional panels from long-lived execution and mandatory decisions | Closing a panel cannot cancel a job, lose a recording, change service policy or strand a decision |
| External catalog | Publish stable data contributions with separate trust and update controls | Review, compatibility, revocation and rollback tests before enabling downloads |

For each migration compare the default configuration, disabled startup,
live changes and reactivation. Verify resource release, old client behavior
and the absence of unexpected reads. Keep mandatory actions and their
receipts under native control throughout.
