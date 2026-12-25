# Built-in extensions

This first slice makes three existing features composable. The desktop
offers device-local switches for two presentation features. The CLI
registers account-scoped model catalogs as built-in provider capabilities.
All implementations ship in the trusted build. There is no package loader,
external execution API or permission grant in this version.

## What a person can change

Open **Settings → Extensions**. Both switches default to on. The desktop
waits for its initial settings read before activating the features. If the
read fails, the switches stay unavailable and the other reports still work.
Changing a switch affects this client immediately.

| Switch | When turned off | What continues |
| --- | --- | --- |
| Token usage | Removes the Tokens tab and Accounts shortcut. An open report releases its worker and Analytics shows Activity. | Collection, retention, saved labels, Activity, Reliability and Voice reports |
| Media previews in replies | Stops deriving previews from links in agent replies and removes those preview strips. | Message text, ordinary links, attachments, tool results and previously started native reads under the existing media policy |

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

### Activity reply processor

[`activity.reply-media`](../client/src/extensions/activity.ts) processes
the projected text of a mounted, non-inherited agent reply. It returns up
to twelve distinct media references using the existing Markdown limits.
The host retains session and file identity, preview eligibility, loading
and rendering. Changes to the text or switch invalidate derived results.
A processor failure leaves the ordinary row visible and logs only the
extension ID once. No processor subscribes to an additional machine stream.

This synchronous, in-process interface is for small trusted transformations.
It does not enforce isolation against arbitrary code. Expensive analysis,
paged history and background outcomes require separate execution and
delivery contracts. A visible row can change or leave the window without
the underlying message being deleted.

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

## Migration boundaries

The following are proposed stages, tracked under engineering epic
`zerus-vs17t`. Only the contracts above ship in the first stage.

| Next area | Boundary to establish | Evidence required |
| --- | --- | --- |
| Model Servers and Overview | Contributed navigation, settings and shared read lifetimes | No disabled startup probe, lost in-flight operation or redundant subscriptions |
| More provider capabilities | Protocol transport, history and compatibility negotiation at the owner | Preserve native receipts and pinned profiles across mixed versions and active-session updates |
| More Activity processors | Separate visible projections, paged history and owner-side background facts | Revision fencing, bounded replay, explicit gaps and a fleet load test |
| Session tools, Tasks and Teams | Split optional panels from long-lived execution and mandatory decisions | Closing a panel cannot cancel a job, lose a recording, change service policy or strand a decision |
| External catalog | Publish stable data contributions with separate trust and update controls | Review, compatibility, revocation and rollback tests before enabling downloads |

For each migration compare the default configuration, disabled startup,
live changes and reactivation. Verify resource release, old client behavior
and the absence of unexpected reads. Keep mandatory actions and their
receipts under native control throughout.
