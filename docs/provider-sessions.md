# Ordinary sessions for trusted process modules

The source SDK offers a small experimental contract, `session/1`. Its
[operator](../scripts/extensions/provider_lab/session_host.py) runs on Linux.
The ordinary sessions it creates can run on Linux and macOS. A trusted
caller approves an exact program, project, computers and launch slots.
The program owns its records, prompts, schedule and interpretation of replies.
The operator has no dependency on the Tasks writer or the Teams roster.

## Who should run it

Only run code you have reviewed. The operator can launch agents and submit
model instructions with your OS and account permissions. Approving a folder
selects a working directory. It does **not** confine the agent to that folder.
Use disposable folders and accounts appropriate for the work. On Linux the
package runs in a separate Bubblewrap process with its own writable state.
It has no SSH, CLI, account, operator database or session transcript access.
This is a trusted-code trial. The trial does not limit all resource use,
protect against a malicious operator, or confine the native agents.

One trusted supervisor is the sole issuer of new actions. A remote worker's
computer owns its launch and input guards and [result inbox](provider-results.md).
No remote process holds a standing delegation to launch further work.
Installation is a Python API in this checkout. There is no desktop switch for
this experiment. A data package cannot obtain this access.

When a tracked agent runs the operator, its new remote sessions can inherit
that agent's [Swarm project](reference.md#projects-and-p2p-synchronization) through the guarded launch. The
installation's project UUID scopes the operator's work. It does not choose
a project in the session list or grant a module permission to move sessions.

## What an author implements

Export `native_step(path, call)` from the reviewed Python file. Keep the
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
| `{"op":"start","id":"a","target":"..."}` | Reserves the next unused slot of that target. A confirmed receipt includes `session`. |
| `{"op":"send","id":"b","session":"...","text":"..."}` | One pending message per handle, 1–256 UTF-8 bytes, plain text. Slash and shell commands and terminal controls are refused. |
| `{"op":"receipt","request":{...}}` | Pass the exact original object. A confirmed send can later include `result`, an unsigned 32-bit integer including zero. |

Use `"result" in reply`. A successful send alone cannot advance work. No
event stream, general interruption, cancellation flag, terminal input or
arbitrary session attachment is granted. The operator appends a standard
instruction with a per-request ticket to the module text. The worker submits
the number through `hgs extension provider result --json`. A result is evidence
of its origin at submission. It cannot establish the quality of the answer.
The request digest covers the module effect. The wire digest covers the
operator's send input. The operator checks both the exact digest and the
target of the immediate terminal receipt. On a mismatch it keeps the outcome
unknown and consults the owner's original delivery record without a resend.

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

## One operator decision

The operator selects a fresh absolute installation directory under a private
parent and approves a program digest independently. Use a fresh project UUID
for a disposable trial. Each target has a machine UUID and a list of launch
slots. A slot names the exact existing directory on its owner, `agent`
(`codex` or `claude`) and optionally `account` and `model`. Omission accepts the
configured defaults for the launch. Prefer explicit IDs. For remote targets
also specify a trusted SSH `alias` configured on both the operator and Zerus.
Verify the SSH host key, machine ID and installed CLI before enrollment.
The result inbox uses the owner's local CLI via batch SSH. Never let a module
choose an alias, path, executable, account or model.

An example for a trusted caller in the source checkout follows. Supply
`reviewed_digest`, `project_uuid`, `targets`, `program`, `root` and `cli`
before running. Both paths and the approval record are operator inputs.

```python
from contextlib import closing
from time import time
from scripts.extensions.provider_lab.session_host import Host

review = dict(package="demo.queue", sha256=reviewed_digest,
              project=project_uuid, targets=targets,
              limit=20, expires=int(time()) + 900)
with closing(Host.install(root, program, review, cli=cli)) as host:
    print(host.generation)
```

Installation is the opt-in. The total effect budget is 1–10,000, the deadline
is within 24 hours, and up to eight targets with eight single-use slots each
are supported. The reviewed package bytes and approval are saved privately.
No further approval is needed per operation within that scope. Agent sign-in,
startup trust, hook and tool permissions keep their own policies.

Reopen with `Host(root, cli=cli)`. Reconcile a lost installation response with
the original directory and `enroll()` only if enrollment is still pending.
Call `host.step()` for a bounded isolated module step and `host.pump()` to
resolve launches, process owner receipts and admit at most one new action.
Drive both from a background loop with backoff and the module's own stop
condition. Keep this blocking I/O off the UI or agent service thread.
A new Codex may need an initial human bootstrap before it has a conversation.
Inspect the specific session listed in `audit()` and handle native prompts
separately. The operator never answers native questions.

## Display and trusted input

An operator can register up to four installations for the existing desktop
preview. In a separate process, open the approved hosts, create
`SessionViews([first, second])` from `session_views` and call
`serve(path)` with a fresh absolute socket path in a private directory.
Set `ZERUS_PROVIDER_V1_SOCKET` to that path when starting a development
desktop. Keep the private operator directories outside the socket directory.
The [view contract](provider-sdk.md) lets the desktop list providers,
display pages, tabs and session groups, submit offered commands and recover command
outcomes. A command changes private state. A subsequent scheduled step may
use that state to direct real agents. Rebuild the registry after updating
or rolling back an installation. The page never receives operator credentials.

An operator with independently verified evidence can call
`host.notify(request, value)`. Persist a fresh random 32-character lowercase
hex request and the exact printable payload (1 to 1,024 UTF-8 bytes)
before admission. The operator gives the module a separate random request
ID. The host checks neither the meaning nor the truth of the payload.
There is no notification call on the worker or display ports. On a lost
reply repeat the exact operator call. It looks up the outcome without
delivering input again. Keep the original program until unknown outcomes
are resolved. An explicit `refused` is terminal. A subsequent decision
needs a new request. An installation accepts at most 10,000 notifications.

The shared lease serializes display and guest operations with each native
dispatch. A busy display may retire a pending offer. Refresh before making
a new decision. On a transport error query the original outcome. If a
controller loop encounters `BlockingIOError`, back off and schedule another
bounded turn. A lost effect response still requires reconciliation.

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
* An uncertain start consumes its slot. Use `recover_start(effect_id, name)`
  with a known session name. Only a matching live origin with the original
  launch UUID can settle it. A different run or conversation never inherits
  a handle. A moved or renamed session can need manual reconciliation.
* Only a bound native refusal can prove non-delivery after admission.
  A valid result for the original request can settle a job even if separate
  native delivery evidence stays unknown. Never infer a new send from that.
* `revoke()` fences new admissions before waiting on the operator lease.
  Already admitted actions can finish. If an owner is unreachable or the
  lease remains busy, closure is pending. Reconcile with `revoke()` again.
  A successful return includes closure of the admitted inboxes. Closing
  the Python object alone does not revoke approval.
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
operations. The guest sees an empty event. It can describe only its own
confirmed starts using opaque handles. The operator checks each against
the indexed start receipt, pinned launch and approved machine. A send or
an unconfirmed start establishes no membership. An approved update can
reuse the original handles. Rebuild the registry at each activation.

The desktop sends only `{"op":"groups","provider":"demo.foundry"}`.
The operator returns the generation and replaces each handle with the
machine, launch, run and conversation UUIDs from the original binding.
The desktop matches all four locally, excludes archives and suppresses
ambiguous claims. A name match never establishes membership. A built-in
binding takes precedence. The provider ID, generation and group ID
together distinguish groups.

A visible desktop polls the discovered providers serially, waiting ten
seconds between passes. One busy read may retain the previous projection
only for the same verified active generation. A second busy read, failed
validation, unavailable installation, hidden window or pause clears it. An explicit
unsupported method is remembered for that registration. The program and
checkpoint are read-only during the probe, including module import.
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
display context only. A selection cannot target a send. The developer
socket and Linux operator are still required.
