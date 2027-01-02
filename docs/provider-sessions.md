# Ordinary sessions for trusted process modules

The [operator](../scripts/extensions/provider_lab/session_host.py) exposes
`session/1` to Python providers. The [desktop manager](provider-sdk.md#install-a-session-provider)
runs it locally on Linux and macOS. The source SDK also supports a Linux
operator with ordinary sessions on both systems. A trusted
caller approves an exact program, project, computers and session slots.
Each slot either starts a new session or binds one specific running session.
The program owns its records, prompts, schedule and interpretation of replies.
The operator has no dependency on the Tasks writer or the Teams roster.

## Who should run it

Only run code you have reviewed. The operator can launch agents and submit
model instructions with your OS and account permissions. When you select an
existing session, its agent receives instructions in the same conversation
with its prior context and permissions. Approving a folder
selects a working directory. It does **not** confine the agent to that folder.
Use disposable folders and accounts appropriate for the work. On Linux the
package runs in a separate Bubblewrap process with its own writable state.
On macOS the desktop uses a separate sandboxed Python worker.
It has no SSH, CLI, account, operator database or session transcript access.
This is a trusted-code trial. The trial does not limit all resource use,
protect against a malicious operator, or confine the native agents.

The operator issues requests. Each executing computer admits its own starts,
sends and optional interrupts through `session.owner/1`. Its local approval, receipts and
[result inbox](provider-results.md) survive a disconnected operator.
The examples below use the source API in this checkout. A desktop
`provider.view/1` file has no session access.

The project UUID scopes the approval. Workers start locally at each owner.
Remote starts do not forward parent relationships, project membership or
startup trust. The operator cannot move a session between projects.

## What an author implements

Export `native_step(path, call)` from one reviewed UTF-8 Python file up to
524,288 bytes (512 KiB), including any desktop header. The same maximum
applies to an approved update and its reverse migration. Keep the
[process limits](provider-sdk.md) for file size, state, time, framing and calls.
The host can restart the process after every step. Return a JSON object for
the operator. All state needed for the next step belongs under `path`.

Only the following calls are available. Targets and session handles are opaque
32-character lower-case hexadecimal strings scoped to the installation.
Effect IDs match `[a-z0-9.-]{1,64}`. Use a unique ID per effect. Another
installation can independently choose that same ID.

| Call | Behavior |
| --- | --- |
| `{"op":"targets"}` | Returns `targets` in the exact approved order. |
| `{"op":"start","id":"a","target":"..."}` | Reserves the next unused slot of that target. A confirmed launch or attachment returns an opaque `session` handle. |
| `{"op":"send","id":"b","session":"...","text":"..."}` | One pending message per handle, 1–256 UTF-8 bytes by default. Slash and shell commands and terminal controls are refused. |
| `{"op":"interrupt","id":"c","session":"...","expected":"b"}` | With [explicit permission](#interrupt-a-submitted-job), request one Escape for the still active Codex turn attributed to send `b`. |
| `{"op":"receipt","request":{...}}` | Pass the exact original object. A confirmed send can later include `result`, an unsigned 32-bit integer including zero. |
| `{"op":"events","after":0}` | With `session.events` version 1, read up to 16 redacted events after the saved cursor. |
| `{"op":"snapshot"}` | With the same option, read the current handles, outstanding sends, observation status and cursor together. |

To send up to 1,024 UTF-8 bytes in a single request, declare
`"maxTextBytes":"1024"` in the [session header](provider-sdk.md#install-a-session-provider).
The operator checks the installed program before reserving a larger message.
Source programs without a header retain the default. Rolling back to a
shorter limit preserves exact receipt lookups, including a zero result.
New requests above that program's limit are refused before admission.
Keep the full request through recovery. Never split a refused instruction
into multiple sends. The simulator still uses 256 bytes.

An approved source program may declare `"resultTextBytes":"384"` in
its session header. This is separate from the outgoing size limit.
Include the integer `"resultTextBytes":384` in each `send` that should
accept a note. Keep the field in the original request for every lookup.
The operator checks every owner's advertised support and the
[individual ticket](provider-results.md#optional-result-text) before
delivery. An authenticated answer can then include the optional string
`resultText` alongside the integer `result`. Absence of text is valid.
Numeric sends never receive notes. This option is absent from the simulator.

Show this choice when approving the program. Notes can be stored and shared
with other agents. Treat the content as untrusted. Keep the same choice
on updates and rollback. Use a fresh installation to change it. The operator
can serve already collected answers to a compatible successor. Removing
the operator clears its wire and result text columns. A note can still be
in the original owner records, provider history or later message bodies.

Use `"result" in reply`. A successful send alone cannot advance work. No
general interruption, cancellation flag, terminal input or
arbitrary session attachment is granted. The module cannot name a session,
choose between launching and attaching, or change the approval. The operator
appends a standard instruction with a per-request ticket to the module text.
The worker submits the number through `hgs extension provider result --json`.
A result is evidence of its origin at submission. It cannot establish the
quality of the answer.
The request digest covers the module effect. The wire digest covers the
operator's send input. The operator checks both the exact digest and the
target of the immediate terminal receipt. On a mismatch it keeps the outcome
unknown and consults the owner's original delivery record without a resend.

### Assignment and reply documents

Declare `"documentBytes":"65536"` in the program header. The desktop
shows the size in both directions when granting or extending access.
Each owner must support [document tickets](provider-results.md#document-tickets).
Keep this choice unchanged across updates and rollback. A change requires
a fresh installation.

On an individual send, keep the short `text` and add either or both fields
below. Save the original request, including exact line endings, for lookup.

* `document` supplies the assignment. The operator binds its UTF-8 SHA-256
  into the reservation and sends the worker a ticket and reading instruction.
  The terminal never needs to paste the document.
* `resultDocumentBytes` is the integer 65536. The guest may receive
  `resultDocument` and its lowercase hexadecimal `resultDocumentSha256`
  with the numeric result. A worker can omit the document. Choose this
  or a short `resultTextBytes` note per send. An assignment permits either.

Each document holds 1–65,536 UTF-8 bytes under the same text rules as a
page document. The rest of the frame keeps the 4 KiB limit. The operator
stores documents separately from the reservation index and clears them
on removal. The owner and provider can retain copies. Keep secrets out.
Treat every returned document as untrusted text.

### Session events and recovery

Declare `API["session.events"] = 1` and call `events` or `snapshot` in
`native_step` **before the first start**. Observation begins on the first
read. There is no replay of a borrowed session's earlier history.
Both reads count toward the four calls per step and consume no operations
from the installation. Older operators can refuse the calls.

A page has `gap:false`, `events` and `cursor`. Each item carries `seq`,
`kind`, `session` and `id`. The latter two are an opaque handle and
your own effect ID. A refused start has no handle. Local `start`, `send`, `interrupt`,
`result` and `refused` entries commit with the corresponding receipt.
Native observations carry a null ID. They can arrive after a result and
describe the session as a whole. A `turn_started`, `turn_ended`,
`attention`, `attention_cleared` or observed `exit` grants no authority
to answer a prompt, retry an effect or advance a task.

Save the page cursor atomically with the changes derived from that page.
Re-reading a cursor can return the same entries. The operator retains
512 entries. A cursor outside the retained range, activation change,
lost native history or first delivery before a successful baseline can
return `{"gap":true}`. Read a snapshot, reconcile outstanding requests
against their exact receipts, then resume after its cursor.

A snapshot contains `cursor` and `sessions`. Each entry has `handle`,
`active` (outstanding send ID or null), `source` and `last` (latest
observed lifecycle kind or null). Source can be `pending`, `available`,
`unsupported`, `unavailable`, `retired` or `exited`. An unsupported or
unreachable owner provides no current lifecycle evidence. The first
Codex conversation stays provisional until authenticated by a result.
For current work hints use the separate activity read below.

Only the trusted operator calls `hgs extension provider events --json`.
Check `sessionAuthority.events == 1`. Bind the owner, grant, key, target,
slot and exact origin. Send `after:null` to establish the private journal
head. Continue with that native cursor, at most 64 source rows at a time.
The owner checks the live binding and access. The operator polls up to four
handles per pump and fences stale responses by activation and origin.
Native positions, identities, payloads and tool arguments stay private.

### Current turn of a submitted message

The trusted source operator can ask the executing computer whether a
specific provider message started the turn still running there. Pass
the send row's `id`, `request`, `digest` and `generation` from `Host.audit`
to `Host.current_turn` in that order. It returns an opaque string on a
match. Treat `None` and errors as no proof. A guest or connected tool
cannot make this call.

For a direct owner query, check
`sessionAuthority.turn == 1` before calling
`hgs extension provider turn --json`. Supply the same `owner`, `grant`,
`key`, `target`, `slot` and `origin` as for events. Omit `after`. Include
the UUID `request` and `input_sha256` from the original send. The owner
looks up the wire digest itself.

* `{"status":"current","request":"…","turn":"…"}` identifies this
  observation with an opaque 64-character hexadecimal value. It requires
  an open result ticket, the recorded submission, a matching terminal
  receipt and prompt hook, and the same active native turn with one input.
* `{"status":"unproven","request":"…"}` means the owner cannot establish
  that link. This includes first messages without a conversation, queued
  input, another prompt with identical text, a completed turn and missing
  evidence. Version 1 supports established Codex conversations on Linux
  and macOS. Other agents return `unproven`.
* Treat `closed`, an invalid binding, any error and an unsupported owner
  as having no current proof.

This read spends no operation, leaves the result pending and sends no
input. The observation can become stale immediately. It grants no right
to interrupt the session. Keep the token and owner request private.

### Interrupt a submitted job

Declare `"interrupt":"1"` in the session header and
`API["session.interrupt"] = 1` in the provider. The desktop asks for
this permission when enabling or extending access. It applies to Codex
slots only. A source operator must also approve `interrupt: True` on
each eligible slot. Omit the field for all other slots. Existing
installations keep their original permissions through upgrades, rollback
and renewal. Changing this choice requires a new installation.

Keep the exact request in your state. Give it its own effect ID. Use the
same handle and the **send ID** of your pending job, never a turn time,
event cursor or native session name.

```python
stop = {"op": "interrupt", "id": "stop-17", "session": handle, "expected": "job-17"}
status = call(stop)
# In a later step, look up the saved request.
outcome = call({"op": "receipt", "request": stop})
```

The operator counts a reservation as one operation and admits at most
one attempt per send. It requires the same program and generation,
confirmed submission and an outstanding result. The owner checks the
[current turn](#current-turn-of-a-submitted-message) again, including
the native turn ID. A provisional first message, another turn, a queued
follow-up, an unsent draft, an open question, recovery or compaction
prevents delivery. The provider cannot choose keys or address a terminal.

A `confirmed` receipt or `interrupt` event means the terminal accepted
the command. The session stays open and the original send still awaits
its own result. Codex receives Escape through the terminal. Input arriving
between the final check and Escape can change which turn receives it.
Do not treat submission or later idleness as cancellation or completion.
On `unknown`, look up only the original receipt. Without affirmative
delivery evidence, the attempt stays unknown even after expiry or
revocation and can block return of a borrowed session or project.

Only a trusted operator calls `hgs extension provider interrupt --json`.
Require `sessionAuthority.turn == 1` and `sessionAuthority.interrupt == 1`.
Use the same owner fields as `send` with the interrupt's own UUID and
input digest. Its `wire` is a JSON string containing exactly `send` (original
send UUID), `input_sha256` (original send digest) and `turn` (owner proof).
Match the complete `{status:"submitted",owner,request,send,turn}` reply.
Use `action` for recovery. A missing reply never permits a second Escape.

### Optional session activity

Set `API["session.activity"] = 1` in the module. Keep calling the ordinary
receipt operation with the exact original send. A confirmed delivery awaiting
a result can now include a hint, for example
`"activity":{"state":"needs_attention","since":1800000000,"sampled":1800000015}`.
Both times are UTC seconds on the operator. They mark the first and latest
observations in an uninterrupted series. Supported states are `working`,
`needs_attention`, `idle`, `exited` and `unreadable`.

The operator samples up to four eligible sends after its ordinary pump
work. For each it requests `inspect SESSION --summary --work-count`.
On a verified live run, `busy` with phase `input` or `approval` means
`needs_attention`. This includes decisions that can only be made in
Terminal. A provider receives no question text or answer capability.
Other busy phases remain `working`.
Only an idle terminal needs an OS sample, and only the count is projected.
If an older owner refuses the option, the operator can still read its
ordinary summary within the same deadline. It never requests process
details as a fallback. The reads share up to three seconds of remaining time and release
the operator lock while waiting for the owner. It checks the
owning machine, session, run, conversation and any approved agent settings.
While a first Codex conversation is still provisional, the operator
omits the hint without reporting a fault or inspecting the new conversation.
A route or identity mismatch or failed inspection cannot reveal another
session's status. No prompt, transcript,
identity, or permission to respond crosses this interface. The first
lookup, an older host, or a gap can leave the hint absent. Hide observations
older than 120 seconds. A failed transport read cannot overwrite a recent
observation. A late reply must still match the generation, pending send and
last poll. An idle turn with observed live jobs counts as working. An idle
turn without evidence about jobs cannot establish an idle member.
Status can change between samples. Never infer
completion, authorize another attempt or answer a native prompt from it.
Foundry and Workroom use this for display only.

### Delivery recovery

Persist the exact body before calling. On a new request only, `absent` allows
the first submission. Save that decision before issuing it. Afterward poll
the original receipt. Wait on `unknown`, including a new reservation. Never
resubmit on timeout, a missing prior receipt or an ambiguous delivery. A
`refused` response includes a reason such as `inactive`, `conflict`, `target`,
`session`, `text`, `busy`, `limit`, `stale`, `permission` or `invalid`.
Handle an unsupported contract before offering work.

Compare [Tide](../scripts/extensions/provider_lab/tide.py) with
[Relay](../examples/relay/relay.py). Both use the same operator. Their
`step` methods are solely for simulation and use different result semantics.
Never mix simulator and native checkpoints.

For a complete example see [Foundry](../examples/foundry/README.md).
It stores a plan in SQLite and handles review, correction, replacement
and a pause for external verification entirely in the package. Its only
session calls are the four above.

For a [reversible policy change](../examples/team-handover/scheduling.md)
on the same sessions, keep the exact original requests in the checkpoint.
The operator copies the checkpoint before collecting the final receipt.
Verify its history before staging and again before stepping the successor.
A scheduler must never invent a new request ID to resolve an uncertain
operation. Both programs in this example share a private state schema.

## One operator decision

The operator selects a fresh absolute installation directory under a private
parent and approves a program digest independently. Use a fresh project UUID
for a disposable trial. Each target has a machine UUID and a list of session
slots. A slot names the exact existing canonical directory on its owner, `agent`
(`codex` or `claude`) and optionally `account` and `model`. Omission accepts the
configured defaults for the launch. Prefer explicit IDs. For remote targets
also specify a trusted SSH `alias` configured on both the operator and Zerus.
Verify the SSH host key, machine ID and installed CLI before enrollment.
The operator uses the owner's local CLI via batch SSH. Never let a module
choose an alias, path, executable, account, server, model or effort.

### Choosing a model

The desktop reads the selected profile's model catalog on the chosen
computer. It does not open an account edit or change any defaults.
Only new sessions with a specific account offer this choice. Model IDs
must start with an ASCII letter or digit and use at most 120 ASCII letters,
digits, dots, underscores or hyphens. The native session journal cannot
retain a longer identity intact. Choosing **Account defaults** leaves
the model unpinned. Neither the catalog nor account data is sent to
the extension.

For a pinned model the operator requires
`sessionAuthority.observedModel: true` from the owner before enrollment.
Each start, send or interrupt repeats the pin in `expected_model`. An older owner
cannot execute this request after a downgrade. Keep the owner current
on each selected computer. Slots without a model keep the original wire
format. Renewing a grant cannot change the approved model.

The launch owner passes an explicit model to the agent. The operator
checks the observed model on binding. A newly launched session with
no model evidence can wait for another poll during the first minute
after reservation. A different ID, including an alias that resolves to
another ID, fails the check. No extra message is sent to discover a model.
Before admitting an instruction the owner compares the effective model
used by `hgs inspect` with the pin and refuses conflicting journal evidence.
Codex may first show the selected model at its empty prompt before its
start hook runs. These are point-in-time checks. They do not prove which
model a remote service actually runs or lock a person's model controls.

### Choosing a model server

For a new session on **This computer**, the owner can select a configured
direct API in place of an account. Start Zerus with
`HGS_MODEL_SERVERS_PREVIEW=1`. Under **Choose agents and computers**, select
Codex for OpenAI Responses or Claude for Anthropic, choose **Model server**
and enter the exact model ID. Check the server name, URL, model and working
folder in the native dialog. Prompts and project data can reach this API.
The session is local even if the API runs on a different computer.

The same private slot in an operator approval looks like this.

```json
{"agent":"codex","folder":"/workspace/demo","server":{"name":"lab","root":"https://api.example.test/local"},"model":"org/edge:q4"}
```

Copy the exact `name` and normalized `base_url` from
`hgs model-server list --json` on this computer. The root is at most 512
ASCII bytes, without credentials, query, trailing slash or API suffix
`/v1`. A model ID has 1–120 ASCII letters, digits or `-_.:/@+`. It cannot
begin with `-` or `/`, or contain an empty, `.` or `..` path component.
Omit `account`, `effort`, `existing` and the target's SSH alias.
`model-catalog/2` can remap an ID and is excluded. To reuse a live
session, use the existing-session picker without a server override.

The operator requires both `sessionAuthority.modelServer` and
`sessionAuthority.observedModel`. The owner binds the route to the slot,
checks the configuration again at launch and checks the live binding
and observed model before each instruction. A changed route cannot
fall back to an account. If the preview is off, a pending launch or
send waits for it to return within the original deadline. A lost
reply remains uncertain. Renewal checks the same route.

The extension receives only its ordinary target handle. It cannot read
the server configuration or start, stop or switch a service. A direct
API may still reject an unknown model. The owner resolves credentials
at native spawn through the [session preview](reference.md#session-preview).

### Choosing reasoning effort

A new slot with both `account` and `model` may also pin `effort`, for
example `"effort":"high"`. Select a level offered by that model on the
chosen computer. Omit the field for the provider default. A literal
`"none"`, where offered, is a specific choice. An existing session
retains its own settings.

An explicit level requires `sessionAuthority.observedEffort: true`
and `expected_effort` on each action. Model-only requests retain their
old format. The owner uses the agent's launch argument codec. At input
admission it checks both values from one local observation, using the
same terminal and history evidence as `hgs inspect`. A missing value can
wait within the same first minute as the model. A different level refuses
immediately. A terminal without a recognized indicator may only have
the last recorded level, or none. These checks cover admission only.

If a selected computer cannot check the settings, finish disabling the
incomplete setup before trying again. Update Zerus there or explicitly
choose the defaults. No fallback is automatic.

### Source example

An example for a trusted caller in the source checkout follows. Supply
`reviewed_digest`, `project_uuid`, `targets`, `program`, `root` and `cli`
before running. Both paths and the approval record are operator inputs.

```python
from contextlib import closing
from time import time
from scripts.extensions.provider_lab.session_host import Host

review = dict(package="demo.queue", sha256=reviewed_digest,
              project=project_uuid, targets=targets,
              limit=20, per_hour=12, expires=int(time()) + 900)
with closing(Host.install(root, program, review, cli=cli)) as host:
    print(host.generation)
```

Installation is the opt-in. The total effect budget is 1–10,000 and the
deadline is within 24 hours. The source operator accepts 1–16 ordered
targets across at most eight computers. Each target has 1–8 single-use
slots, with at most 64 total across the installation. The desktop uses
one slot per target and at most four computers. The desktop reads the
requested total from the program's [session header](provider-sdk.md)
(`operationLimit`, default 128). It checks the native acknowledgement
against the reviewed program when enabling or extending access. The
source operator always uses the explicit `limit` in its approval.
The reviewed package
bytes and approval are saved privately.
No further approval is needed per operation within that scope. Agent sign-in,
startup trust, hook and tool permissions keep their own policies.

The operator enforces the total across all destinations. Each owner also
enforces that ceiling independently and counts starts, sends and interrupts together
over a rolling hour. Optional `per_hour` defaults to the original limit.
Every admitted start consumes one slot, including an uncertain start.
There is one outstanding result per worker. The operator cannot move a
slot, change its launch settings or recover consumed capacity by upgrading.

Use one current coordinator and keep its registry and operator directory
together. The desktop records which owners may have received a grant and
when shutdown starts in the separate registry. It also checks a digest of
the ordered requests, destinations and payloads before dispatch. Restoring
only an older operator journal or substituting a different reservation at
the same count stops dispatch and leaves **Finish disabling** available.
This cannot detect a coherent rewind of both stores. Never clone or resume
a backup of a live installation. If the coordinator is lost, suspend the
grant independently on every owning computer before installing again.

### Use an existing session

The desktop resolves a selected session from its native listing and shows
the name, computer, folder and session ID for review. After confirmation,
the operator asks the owner for the live process identity. It checks the
machine, name, launch, session, run and conversation against the selection
before enrolling any owner. A stale selection needs fresh review. Other
slots in the same installation can still request new sessions.

In the source SDK, obtain the full `origin` on the owning computer with
`hgs extension provider origin NAME --json`. Compare its machine, name
and IDs to the independently selected worker. Include the complete object
under `existing` in the approved slot. For example, given the verified
origin, machine UUID and canonical folder of an existing Codex session,
set the following targets before calling `Host.install`.

```python
targets = [dict(machine=machine_uuid,
                slots=[dict(agent="codex", folder=folder, existing=origin)])]
```

The origin contains `machine_id`, `name`, `launch_id`, `session_id`,
`run_id`, `conversation_id` and `fingerprint`. Keep it private. Only
tracked original Codex, Claude and Kimi Code runs with a verified live process,
launch ID and established conversation qualify. A missing, ambiguous,
paused, resumed or replaced session cannot take the slot. Omitting
`existing` requests a new Codex or Claude session. An explicit `null` is invalid.

For Kimi Code, select a running session that has already received a message.
Set `agent="kimi"` and supply the complete `existing` object. Preserve the
literal `session_` prefix of its `conversation_id` followed by a canonical
lowercase nonzero UUID. Legacy Kimi CLI IDs, fresh Kimi launches and effort
overrides are unsupported. The operator waits for idle before sending a job.

An attachment costs one start and consumes its slot. It sends no input
and never falls back to launching a replacement. Subsequent sends wait
for an idle session and require the approved origin. A compatible update
retains the same handle, worker and spent slot. A second installation
cannot claim that launch while the first approval remains active or has
an unsettled native admission. After release, a new approval for that
worker prevents a delayed update from reclaiming it. Disabling access
leaves the selected session running.

This claim coordinates session providers. The person can still use the
session, and other authorized senders can still submit messages. A grant
does not reserve the conversation exclusively. Check for other activity
before assigning work.

Teams retains control of members on active and paused teams even with
the Teams preview turned off. This includes a launch that the actor has
submitted but has yet to bind to its roster. An interrupted launch stays
reserved while Teams checks its original launch ID. A separate
[parked queue transfer](../examples/team-handover/workroom.md#use-three-existing-team-members)
can authorize members of the paused team for its exact transfer UUID and
program digest. The owner checks that reservation on enrollment, attachment
and send. A normal pause grants no session access. Complete or discard
the transfer before approving a different program.

## Extend a running session provider

In **Local providers**, choose **Extend access…** before the deadline.
Review the program, ordered targets and both deadlines. The new deadline is 24 hours from the start of this review.
The same installation keeps its agents, results, in-flight work, pending
recovery requests and remaining budget. The original limit on starts
and messages stays in place. Hourly limits and separate automation approvals
keep their original terms. There is no automatic renewal.

Let running companion tools finish first, including any terminal Build.
During a measurement the desktop can report that the installation is busy.
Before pausing dispatch, Zerus checks every computer for compatibility,
the original grant, folders and attached sessions. A failed check leaves
the previous deadline in place. If an attached worker has changed, inspect
that session before continuing. Extending cannot replace a worker.

After these checks, Zerus pauses scheduling while the owners apply the
decision. A disconnection or a change between check and apply can leave
the renewal incomplete. Reconnect and use **Finish extension…** before
the previous deadline. This reuses the saved requests and deadline.
After all computers confirm, refresh open pages and review any pending
tool action again. If an owner can no longer accept the decision, choose
**Disable**. When the old deadline passes during a partial renewal,
finish disabling on every computer. An owner that already accepted the
extension can retain it until the new deadline or explicit revocation.

Use a compatible companion kit after renewal. If an older kit reports a
store error, disconnect it and verify the updated kit before reconnecting.
An older desktop may show a renewed installation as unavailable after
rollback. In that case [suspend the grant](#stop-a-module-on-this-computer)
with `hgs extension provider suspend --json` on each owning computer
and finish disabling from a compatible desktop.

## Stop a module on this computer

From a local terminal, list session approvals on the executing computer.
This works without the coordinator. It exposes no key, prompt or ticket.

```bash
echo '{}' | hgs extension provider access --json
```

Check the package, project, generation and digest. Use the response's
`owner` and the selected entry's `grant` in the following commands. For more
than 25 entries, pass the returned `next` as `after`. The largest page is 100.

```bash
printf '{"owner":"%s","grant":"%s"}\n' "$owner" "$grant" | hgs extension provider suspend --json
```

Suspension prevents new admissions immediately on **this computer**.
It also blocks replacement approvals for this package and project, including
during an interrupted upgrade. Existing agents keep running. Work already
admitted can finish. Other computers retain their own decisions. To permit
fresh enrollment later, use the same two IDs with `unblock`. Nothing resumes
automatically. Only the most recent approval can change this setting.
Both local controls refuse agent callers. This protection assumes a trusted
operator and trusted SSH account. It cannot confine someone with the user's
full OS access.

## Owner protocol

The trusted operator checks `sessionAuthority.api` in
`hgs extension provider --describe`. An owner without this API cannot
enroll. `sessionAuthority.maxTargets` advertises the number of distinct
targets that owner can accept. Current owners advertise 16. The operator
assumes eight for older owners that omit the field and checks each
computer's count before sending its approval.
An owner with any existing-session slot must also advertise
`sessionAuthority.existingSession` as `true`. Check that
`sessionAuthority.existingAgents` lists each selected agent. An owner
that omits the list can accept only `codex` and `claude` attachments.
Each action uses `hgs extension provider OP --json`. Pass control material
on standard input only. Before a remote effect the local `caller` check
applies the same hosted-caller guard as ordinary forwarding. No arguments,
environment or arbitrary commands come from the module.

* `authorize` takes the [grant fields](provider-results.md), including a fresh
  key, plus `owner`, `per_hour` and the owner's flattened `slots`. Each slot
  includes its opaque 32-hex `target` and zero-based `slot` from 0 to 7.
  One owner approval can contain up to 64 slots and 256 KiB of JSON.
  Record the complete request before contacting the owner. Repeating the
  identical approval recovers a lost response. An inbox created by `grant`
  can never gain this authority. The optional boolean `pinned` in the
  authorization receipt binds that installation to the approved program.
  The operator saves it with the grant. If any owner returned `true`,
  `host.program_pinned()` is true and upgrade and rollback stop before
  revoking any approval.
  For rotation supply the previous
  `{grant,key}` under `previous` after closing every original owner.
* `renew` requires `sessionAuthority.renew: true`. Supply `grant`, a new
  UUID `request`, `approval` and the proposed integer `expires` in Unix
  seconds. Use the original authorization body including its key and
  ordered slots, omit `previous` and set `approval.expires` to the current
  deadline. The new deadline must be later and within 24 hours of the
  owner's clock. First send this request with `check: true` to each owner.
  A read-only check returns `{status:"eligible",grant,request,expires}`.
  It reserves nothing. Persist the decision and the per-owner request IDs
  before sending the same requests without `check`. Each owner checks the
  scope again and records the deadline and receipt together. Require
  `{status:"renewed",grant,request,expires}` with the exact request values.
  A closed grant returns `{status:"closed"}`. Any other reply or error
  leaves the extension unconfirmed. Recover a lost reply only with the
  original request while the grant and pins still match. An attached
  worker may exit after commit. Its exact receipt remains readable,
  while a new renewal or send still requires the live original worker.
  This operation issues no start, message or result ticket.
* `start` binds `grant`, `key`, `request`, `input_sha256`, `target` and `slot`.
  The owner checks the directory identity. For a fresh slot it constructs the launch.
  Its receipt pins the initial session and run as well as the launch ID.
  For an existing slot the owner rechecks the approved live origin and
  records `{status:"attached",owner,request,origin}` in the admission
  transaction. The request UUID identifies this attachment. The origin
  retains the earlier launch UUID. Only that exact owner receipt can
  confirm the handle, including during recovery through `action`.
* Some new Codex sessions have a ready prompt before their first conversation
  exists. Check `sessionAuthority.firstMessage` and the session's native
  `first_message_can_send` flag. Only for that case, `first` accepts
  `{name,session_id}` and returns a provisional origin. Its empty conversation
  ID means exactly that the same launch still has no conversation. Only a
  session approval that owns that launch can reserve this ticket.
* `send` adds the original `origin` and a string `wire` holding the exact
  UTF-8 input. Established conversations require `only_when_idle:true`.
  The provisional send requires `only_when_idle:false` and an empty expected
  conversation. The native child checks the first prompt again under the
  input lock and refuses pending settings. Maximum 16 KiB for the request
  and 4096 bytes for the wire. The pending result ticket, worker identity,
  launch settings and original request must match at admission.
* The owner commits a unique request before invoking the native CLI. This
  commit is admission. A duplicate reads the recorded decision. The owner
  keeps a digest of the wire and the outcome. It never retries input.
  `action` takes the first four fields of `start` to read that outcome.
  Treat `absent` after a lost response as uncertain. Never retry a launch
  or message because a receipt is missing.
* For an existing slot only, a direct `start` or `send` response of exactly
  `{status:"busy",owner,request}` with the matching owner and request
  proves the owner did not admit it. The operator keeps that reservation
  with an `owner_busy` advisory. A later pump can use the same request,
  ticket and bytes without spending another slot or budget unit. A
  timeout, malformed reply or later `action` lookup cannot grant a retry.
* `revoke` closes the local approval and inbox together. If enrollment lost
  its response, `close` takes `owner`, `package`, `project`, `generation`
  and `key` and fences even a delayed enrollment. Pre-authority operator
  stores permit inspection and cleanup only. Enroll a fresh installation
  for new work. Keep each operator store with its matching source version.

Reopen with `Host(root, cli=cli)`. Reconcile a lost installation response with
the original directory and `enroll()` only if enrollment is still pending.
Call `host.step()` for a bounded isolated module step and `host.pump()` to
resolve launches, process owner receipts and admit at most one new action.
Drive both from a background loop with backoff and the module's own stop
condition. Keep this blocking I/O off the UI or agent service thread.
For a fresh Codex the first job itself can open the conversation. The owner
checks the exact launch and process, original first terminal receipt, prompt
acknowledgement and first main SessionStart before accepting the result. The
active result receipt for that job includes the verified `origin`. The operator
saves it for future sends in the same transaction as the answer. The first
delivery record retains its empty conversation ID for recovery. A group that
needs a conversation ID waits for this result. A new conversation cannot
inherit the request. If the owner admitted the first job but the terminal
proved it was never offered, the launch shows `first_not_offered`. Further
jobs for that handle return `refused/session` without spending another slot.
Older owners without first-message support must have
an established conversation. Inspect the specific session listed in
`audit()` and handle native prompts separately. The operator never answers
native questions.

## Display and trusted input

An operator can register up to four installations for the existing desktop
preview. In a separate process, open the approved hosts, create
`SessionViews([first, second])` from `session_views` and call
`serve(path)` with a fresh absolute socket path in a private directory.
Keep the private operator directories outside the socket directory.

On Linux, use the socket name `views.sock` inside a dedicated directory
owned by your desktop user. Use mode 0700 on the directory and set umask
0077 before binding. In the running app, choose **Settings → Extensions
→ Local providers → Connect local console…**. Select the directory and
confirm only an operator you trust. Its pages receive actions, text and
files you submit to them. The panel supports page views, commands and
outcome checks. Its page names and tickets stay separate from installed
providers. It never grants access to sessions. The operator continues to
use any authority already approved for it.

The panel stays connected across navigation to show groups and notices.
Use **Disconnect** to end it. Disconnecting preserves the installation and
any action already submitted. If the socket is replaced,
disconnect and review a new connection. Check uncertain outcomes before
submitting more work. This mode requires Linux procfs and a matching
local user. It never stores the path as a startup preference.

For session tabs from a source console, set `ZERUS_PROVIDER_V1_SOCKET` to the socket
path when starting a development desktop. This selects the operator for
the entire process and temporarily replaces installed provider views.
The [view contract](provider-sdk.md) lets the desktop list providers,
display pages, tabs and session groups, submit offered commands and recover command
outcomes. A command changes private state. A subsequent scheduled step may
use that state to direct real agents. Rebuild the registry after updating
or rolling back an installation. The page never receives operator credentials.

### Attach a reviewed local tool

On Linux and macOS, open the active provider page, select **Companion
tools** and choose **Connect kit**. Select the unpacked kit's
`SHA256SUMS`. Verify its digest against a trusted source before granting
access. This is a separate decision for each installation and exact
kit version. Opening the page and connecting only read the kit as data.
Even previewing an action runs code with your account's file and network
permissions. Disconnect before moving or replacing the kit. The desktop
keeps scheduling the installation, including when no tool is connected.

A trusted local companion can open
`session_desktop.local_tool(registry, package_id, program_sha256, generation=generation)`
as a context manager. Pass the public active generation from the
[desktop protocol](provider-sdk.md#companion-tools). Reading an older or
newer registry must never change its schema. Unsupported layouts refuse.
This is same-user Python code with database access.
Never pass that object to a module or the renderer. The registry must
match an enabled installation. Each lease checks its record, generation,
program and reservations. The desktop remains the sole scheduler. The
tool cannot start sessions or manage grants through this interface.

Bind a proposal to the installation ID, generation, digest and deadline
and to the exact reviewed inputs. Disclose all local effects. Recheck
before admission and journal the result before notifying. A busy read can
be repeated. A lost action response requires looking up the original
reservation. Allow enough time to save the receipt behind an active
desktop tick. The Foundry and WhiteWh integration tests exercise separate
protocols over this same attachment.

**Last tool action** shows the latest approved action on the provider
page and under **Settings** for the installation, including after expiry
or disable. The desktop saves the operation, hashes and start time
before launch. It records a bounded result when available. It never
replays from this record. Check the original tool's journal when an
outcome is unknown. A read-only status check leaves the record in place.
A subsequent approved action replaces it. Removal clears both the
connection and the last record. Disable closes scheduling immediately.
It does not undo admitted work. An external process may finish without
being able to deliver its result. Check the affected files and local
refs before starting new work.

An operator with independently verified evidence can call
`host.notify(request, value)`. Persist a fresh random 32-character lowercase
hex request and the exact printable payload (1 to 1,024 UTF-8 bytes)
before admission. The operator gives the module a separate random request
ID. The host checks neither the meaning nor the truth of the payload.
There is no notification call on the worker or display ports. On a lost
reply, read the original admission and call
`host.notify(request, value, lookup_guest=recorded_guest_id)` from the
trusted operator. Pin all three values in the recovery review. This
form requires the exact recorded generation, request, input digest and
guest ID inside the transaction. It refuses a missing or changed row,
including one removed after review. It looks up the outcome without
delivering input again. Keep the original program until unknown outcomes
are resolved. An explicit `refused` is terminal. A subsequent decision
needs a new request. An installation accepts at most 10,000 notifications.

The shared lease serializes display and guest operations with each native
dispatch. A busy display may retire a pending offer. Refresh before making
a new decision. On a transport error query the original outcome. If a
controller loop encounters `BlockingIOError`, back off and schedule another
bounded turn. A lost effect response still requires reconciliation.

## Retire one missing result

The trusted source operator can call
`Host.abandon_result(effect_id, request, digest, generation)` after an
explicit decision on one confirmed, submitted send. Bind the original
effect ID, request UUID, SHA-256 of the stored request body and active
generation. The guest has no operation to close a ticket.

The original owner's receipt decides the outcome. A winning result
returns `confirmed`. A successful closure returns `abandoned` and keeps
`delivery=submitted` in the audit. The exact guest receipt then reports
`refused` with reason `abandoned`. This is a refusal to accept a result
for an already delivered request. Future sends on that handle are
refused. Neither result stops a process or restores budget. Keep
unresolved delivery separate. After a lost reply the pump checks the
original ticket and cannot issue a closure or repeat the send. Keep the
current operator tooling with the journal. Earlier operators do not
recognize retired handles. This also applies when rolling guest code back.

## Updating

Use the [transition guide](../scripts/extensions/provider_lab/updates.md)
to approve new executable bytes, resume a migration, cancel a staged change
or roll back. New generations inherit the original scope, outstanding
request IDs, deadline and remaining budget. A changed checkpoint or program
before rotation leaves the original installation available for cancellation.
Retain the complete private directory for recovery.

## Recovery and retirement

* Read `audit(after=0, limit=100)` by increasing sequence. It omits text,
  credentials and tickets. Recheck a page to see changed outcomes. A busy
  session delays its own input. An unavailable owner can leave an advisory
  and an unknown effect. An absent registration on an active owner leaves
  the result pending with an `invalid_receipt` advisory. Neither condition
  authorizes a replay. Check again after connectivity returns.
  Each effect retains its generation, program digest and original wire
  digest where available. For installations removed by older code the
  erased wire digest cannot be reconstructed. A `declining` send waits for
  proof that an earlier result registration is absent or abandoned. No
  message can be submitted from this state.
* Read `control(after=0, limit=100)` for the separate private decision
  history, including approval, command and notification outcomes, staged
  versions and cancellations (paired by request ID), generation
  changes, revocation and removal. An approval records the budget and
  scope at that point. It does not imply successful enrollment. Keep this
  audit private. Do not publish request payloads or credentials.
* An uncertain start consumes its slot. The pump checks the original owner
  receipt. Manual `recover_start(effect_id, name)` requires both that receipt
  and a matching live origin. Without the receipt the start remains unknown.
  A different run or conversation never inherits
  a handle. A moved or renamed session can need manual reconciliation.
* Only a bound native refusal can prove non-delivery after admission.
  A valid result for the original request can settle a job even if separate
  native delivery evidence stays unknown. Never infer a new send from that.
* `revoke()` fences new admissions before waiting on the operator lease.
  Already admitted actions can finish. If an owner is unreachable or the
  lease remains busy, closure is pending. Reconcile with `revoke()` again.
  The operator attempts all reachable owners even when one is offline.
  Success requires closure on every enrolled owner. Closing
  the Python object alone does not revoke approval.
* The owner checks up to 64 unsettled sends after it commits a revocation.
  When another installation requests a session, the owner checks for late
  evidence from closed grants before considering that claim. Neither check
  needs keys from a removed installation. A matching original receipt or
  a proven native refusal can settle a send. If evidence is unavailable,
  the owner keeps the claim and sends nothing. A successful check alone
  cannot authorize a new installation.
* After successful revocation and before removal, `host.closed_action(request_id)`
  looks up the original owner decision for a request from the current
  generation. Use the private audit's `request` UUID. The owner can settle
  a prior admission from native delivery evidence. No user input is sent.
  An unknown delivery stays uncertain even if the owner verifies that the
  sender is no longer active.
  Keep the original private sender lock and owner journal together. A lost
  or replaced lock cannot prove exit. An unresolved send then keeps a
  borrowed queue parked, even when the owner wants to discard all results.
  After a successful discard the unresolved session remains unavailable
  to new providers. Use another session or recover the original receipt.
* `remove()` revokes first, then discards the installed executable and control
  material from the active records. It retains user state and audit history.
  This is logical removal, not secure erasure. It never deletes working
  folders, stops agents, alters other installations or allows a new module
  to take over an old handle. Use separate session controls for cleanup.

See the [qualification procedure](extension-provider-qualification.md#native-session-operator)
for isolated tests and the remaining conditions for full replacement.

## Session groups

The [optional groups method](provider-sdk.md#optional-methods) makes an
installation visible in the ordinary Sessions list. It grants no session
operations. The guest normally sees an empty event. It can describe only its own
confirmed starts using opaque handles. The operator checks each against
the indexed start receipt, pinned launch and approved machine. An attached
member must match the complete origin on the approved slot. A send or
an unconfirmed start establishes no membership. An approved update can
reuse the original handles. Rebuild the registry at each activation.

The renderer sends `{"op":"groups","provider":"demo.foundry"}`.
For the embedded operator the native desktop adds `"notices":"1"` to
that request. The external display socket keeps the original request.
Only modules advertising integer `API["notices"] = 1` receive
`{"features":["notices/1"]}` for this read. Their optional
[notices](provider-sdk.md#optional-methods) are displayed together on
**Local providers**, even with no members. Selecting **Open** switches
pages without submitting a command. An older client can still read the
same provider's groups without notices. Resolving a member never requests them.
The operator returns the generation and replaces each handle with the
machine, launch and run UUIDs and the full native conversation ID from
the original binding. For an attached Kimi session this includes the
`session_` prefix. Removing that prefix changes the identity.
The desktop matches all four locally, excludes archives and suppresses
ambiguous claims. A name match never establishes membership. A built-in
binding takes precedence. The provider ID, generation and group ID
together distinguish groups.

A visible desktop polls the discovered providers serially, waiting ten
seconds between passes. One busy read may retain the previous membership
only for the same verified active generation. Notices clear on the first
busy read. A second busy read, failed
validation, unavailable installation, hidden window or pause clears it. An explicit
unsupported method is remembered for that generation in one operator
journal row, even across desktop restarts. A new generation probes again.
An empty result or a failed read never suppresses a future probe. The
program and checkpoint are read-only during the probe, including module import.
No guest effect port or view command is available in this call.

Groups stay within the current project. A member can nest under the
primary only when both are roots. Native parent links, archived parent
containers, filters and catalog assignments keep their meaning. The
card opens the provider's ordinary tab by default.

### Member tabs

With [`memberTabs`](provider-sdk.md#optional-methods) the operator adds a
`selection` to each projected member. Its wire form is `member.` followed
by 32 lowercase hex digits. It binds the activation, group ID, private
start handle and confirmed origin. Polling, relabeling or reordering
the same member keeps the selection stable. No table of past selections
is needed. Opening the strip selects that member. Ordinary tabs retain
their temporary random selections.

The operator resolves the selection against the current read-only roster
under the installation lease for a view and again for a command. The
provider receives its own handle. The desktop cannot pass a handle,
session name or machine identity in a display request. An offer for a
different member, revision or activation cannot authorize a change.
Outcome lookup uses the original ticket even after a handover. This is
display context only. A selection cannot target a send. Installed
`provider.session/1` modules use the same member binding directly.
The developer socket is required only for a separate source operator.
