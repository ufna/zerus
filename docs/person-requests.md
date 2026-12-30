# Person requests: request-bound person authority

Status: design accepted 2026-11-18 (`zerus-46l1q`); S0 (text) lands with this
file, later slices cite it. Owner direction 2026-11-18: an agent may change
anything at the person's request; the owner's decisions of that day are at the
end. References are to main `29b256361`, before S0 changed the guide text.

## Rule

When the person asks a session for something in their own message, that session
may do it as the person, person-only actions included. A message relayed by
another agent, a task dispatch, a team hand-out, a timer, recovery or a resume
grants nothing. A child or team member acts for the person only when the person
messaged it directly. Sign-in, passwords, keys and payment stay with the person
except for the project owner's limited Mac testing permission below.

A standing request in the person's own message ("from now on ...", "always
...") counts until the person withdraws it. A team's Confirm folder and Zerus
hook trust setting (`confirm_trust`) is the person's standing choice for its
members' trust prompts: folder trust, and Codex's trust for Zerus's own and the
team's committed hooks, recorded before a Codex member starts; Codex's hook review
itself stays with the person (`zerus-f67qp`, decision 4).
The person may ask an agent to turn automatic tool approvals on (decision 2).

The desktop's Child sessions setting is a separate standing instruction
for the original launcher. Trust everything (dangerous) defaults to all
working folders, verified Git roots and the Codex account and project
command hooks listed before launch. The two folder-list modes require
a selected folder. Trusted startup also covers installed Zerus hooks.
Manual delegates nothing. These modes never give a parent permission
to answer a remaining card. See the
[child session settings](reference.md#child-sessions) for scope and limits.

The rule is also in AGENTS.md, CLAUDE.md and `hgs guide`. Where a
product check below still refuses, the agent reports the refusal to the person
and never routes around it (no detaching, other service managers, accounts or
GUI helpers). A standing request is an instruction only: it makes no person
turn (below), so where a product check needs one the agent reports the refusal.

## Mac window validation in this repository

On 2026-12-31 the project owner granted standing permission to unlock the
owner's existing macOS desktop when a requested Zerus window test needs
visible frames. The agent performing that test may use the normal lock
screen without asking again. The owner can withdraw this permission.

- Verify the designated test Mac, the active console account and the lock
  state. Leave an already open desktop alone. A temporary display sleep
  assertion may cover the running test and must end with it.
- Use only a protected input path and an authentication method provided
  by the owner for this purpose. Never record a secret in tool arguments,
  scripts, logs, project memory or reports. Permission to run a command
  with elevated privileges alone does not grant screen access.
- If the account is uncertain, authentication fails or suitable input
  is unavailable, stop the unlock attempt, continue checks that do not
  need a visible window and report what prevented the visual test.
- This permission covers only that existing desktop. It leaves login
  after logout or restart, account changes, keychain access, payments
  and security settings with the owner. It changes no Zerus permission,
  approval or sign-in behavior for users of the application.

## Original refusal inventory before S1

P = product check, I = written rule only.

| # | Refused | Check | Where |
|---|---|---|---|
| T1 | any `hgs task` from an unmarked process below a marked agent | ancestry walk for `HGS_SESSION`/`HGS_RUN_ID` (kept) | `src/caller/ancestry.rs:7-18`; `extensions/tasks/cli/mod.rs:391`, `:421`; `src/cli.rs:2000` |
| T2 | an unproven DeepSeek tool call as the person (kept) | `hosted_agent_call()` | `extensions/tasks/cli/mod.rs:414-416` |
| T3 | `task cutover --hold` | actor must be Person | `extensions/tasks/cli/cutover.rs:38-39`; `crates/replica/src/project.rs:168-169` |
| T4 | `task cancel-attempt` | same | `extensions/tasks/cli/cancel_attempt.rs:64-69` |
| T5 | `task review-copy --confirm` | same | `extensions/tasks/cli/copy_review.rs:29-31` |
| T6 | `task start-plan`/`start-deliver` (window Start protocol, kept) | same | `extensions/tasks/cli/dispatch.rs:265-267` |
| T7 | `task cancel` of a task sent to the caller | executor is caller | `extensions/tasks/cli/mod.rs:1942-1948` |
| T8 | ordinary commands on a live team's task | `TaskActor::Agent`; a CLI Person passes at `:55-57` | `src/teams/tasks/policy.rs:69-74` |
| T9 | `--target` on a task an agent files | own session only | `extensions/tasks/cli/mod.rs:1162-1164` |
| M1 | 16 `hgs team` verbs, for every CLI caller | first word, `person_gesture_required` | `src/teams/cli.rs:34-55`; `src/desktop/teams/person_actions.rs:13-18` |
| M2 | other team mutations by a CLI Person | caller is Person | `src/teams/cli.rs:61-62` |
| M3 | a Person write without a window permit | writer gate | `src/teams/ops/apply.rs:119-120` |
| M4 | person-only operations | operation table | `src/teams/ops/authority.rs:21`, `:26-28`, `:35-36`, `:42`, `:71-85` |
| M5 | `team preview on/off` | caller is a Session | `src/teams/mod.rs:119-123` |
| M6 | `team catalog`, `template`, `base`, `waiting` | actor must be Person | `src/teams/cli/actor.rs:192-196` |
| M7 | ending a stage, the person's hold, resuming what the person paused or stopped, hard acceptance gate, initial plan | per-operation check | `src/teams/ops/decisions.rs:172-175`, `queue.rs:318-322`, `team.rs:114-115`, `members.rs:153-155`, `phase_controls.rs:147-150`, `rework.rs:25-28`, `publication.rs:90-92` |
| M8 | an unmarked command under a live agent or host (kept) | `agent_above` | `src/teams/caller.rs:241-249` |
| M9 | standing confirmation covers member folder trust and self-exit resume, not hook trust | delegation flags | `src/desktop/teams/confirm/policy.rs:90-99`, `engine.rs:223-232` |
| A1 | `hgs answer` to Codex sandbox setup | `agent_caller()` | `src/state/codex_sandbox.rs:194-197` |
| A2 | `hgs answer` to a Kimi cache choice other than Compact, or not by the launch parent | same | `src/state/kimi_cache_hint.rs:314-318` |
| A3 | forwarded answers to A1 and A2 | question ID prefix | `src/cli.rs:2033-2040` |
| F1 | `hgs @peer task`, `team`, `question-routing` | `PERSON_ONLY_FORWARDED` | `src/cli.rs:1935`, `:2003-2010` |
| F2 | one child's `question-routing` switch | `agent_refusal()` | `src/state/question_routing.rs:147-158` |
| F3 | `mobile-peer` forwarding (kept) | `agent_caller()` | `src/mobile_peers.rs:1436`, `:1461` |
| D | window-only controls: automatic approvals, question-route switch and latch, maintenance policy, Terminate+Remove other-program stop, keyless input release, notification control, ownership, cache maintenance | native frontend permit | `client/core/src/desktop/ui_requests.rs:24-138`; `src/desktop/ui_authority.rs:710-739` |
| I1 | "Only person accepts Done" (contradicted `extensions/tasks/cli/mod.rs:82`) | none for ordinary tasks (`crates/replica/src/task.rs:1102-1126`) | `extensions/tasks/cli/guide.md:28` |
| I2 | "Agents cannot cancel dispatched tasks" | only T7 | `tasks.md:33` |
| I3 | stop, kill, archive and `--with-children` need the owner's permission | none | `index.md:29-30`; `stop.md:3-4`, `:20` |
| I4 | folder trust needs the owner; only the person trusts hooks | none for `hgs answer` (`src/state/questions.rs:971-1020`) | `launch.md:18`; `docs/reference.md:836-837` |
| I5 | startup trust and permission changes remain manual | D only | AGENTS.md and CLAUDE.md, automatic approvals paragraph |
| I6 | Teams window confirmation and the team pages' Never lists | M1-M7, T8 | `team.md:32-37`, `:49`; `team-lead.md:42-43`, `:51-54`; `team-planning.md:42-43`; `team-rework.md:34-35` |
| I7 | cancel-attempt and plans are the person's | T4, T6 | `tasks.md:26`, `:35`, `:37` |
| I8 | commit, push, gateway, status semantics, Stable publication | Standing owner authorization covers ordinary Astra delivery through local Arch and Mac updates. Separate owner decisions still apply to gateways, status semantics and Stable publication. | AGENTS.md and CLAUDE.md |

Trust, approvals and sign-in are kept out of the parent question route
(`src/state/parent_link.rs:267-289`, `src/desktop/question_route.rs:16-18`); that
is routing, not a refusal.

## Who started a turn, today

Zerus cannot tell that a turn was started by the person.

- Every `hgs send` caller reaches one receipt writer. The request is
  `deny_unknown_fields` (`src/state/input.rs:47-59`); `Origin` is never stored
  (`:1724-1729`); the receipt has no sender (`:2194-2196`). The session record
  keeps only the last send (`:2219-2224`).
- An agent's send is recorded in `graph/sends.sqlite3` only when its caller
  proof holds (`src/state/session_graph/sends.rs:272-300`); otherwise it goes
  through with no sender (`src/cli.rs:885-895`) and looks like the person's.
- Positive person evidence exists at admission only: the window's deferred-send
  frontend admission (`src/desktop/deferred_send/runtime.rs:291`) and the phone
  connector's journal. The window's direct route
  (`client/src-tauri/src/composer/send.rs:1538-1543`) and terminal typing leave
  none. The deferred-send table also holds service question routes
  (`runtime.rs:420`).
- Prompt hooks set `input_seen_at`, `turn_started` and `prompt`
  (`src/state/journal.rs:1634-1657`) without a request ID. Only Kimi's first
  typed turn is bound to its request by text
  (`src/state/input/acceptance/kimi_order.rs:57-75`).

## Design

**Person message mark (S1).** Written only where Zerus admits a message the
person typed: at the deferred-send frontend admission, in the same transaction
as its original row; later the phone send (connector-service caller proof), the
window's direct route and the creation dialog's first prompt. Fields:
request_id, machine, session_id, run_id, conversation_id, origin
(desktop|phone), text SHA-256, time. Bounded and indexed. Question routes,
`hgs send`, launches, hand-outs, dispatches, timers, recovery and keep-warm
never write it.

**Person turn.** The prompt hook sets `person_turn` on the session record when
`input_pending_request` is a marked message for this run and conversation, the
prompt hash equals its `submitted_text` hash, and `input_seen_at` is later than
`input_pending_at`. It is cleared by the next receipt from anyone, by any later
prompt other than the agent's own subagent or background-job notice (a
`peer_message` counts as another sender), by a run or conversation change, and
after 12 hours at most (decision 1). Unknown cases fail closed.

**Use.** `caller::person_request()` runs the existing session proof, then
requires a live person turn and the matching mark, and returns a non-Clone,
non-Deserialize `PersonRequest`. Writers accept it where they now require
Person or the window permit and check the same request a last time at the one
person-authority serialization point, the state lock that every end of a
person turn takes, before their first durable write and held through their
last (a send: under the input writer's own lock before anything is typed).
That lock is always taken last, and a writer waits for it no longer than its
deadline, then refuses, nothing written. Each writer stores
`person_request {machine, session_id, run_id, conversation_id, request_id,
origin}` with the acting session: tasks keep `Actor::Agent` plus this field (no
new Actor variant in replicated documents); Teams adds
`PersonOrigin::AgentRequest` (`src/teams/ops/types.rs:32-35`); answers add it to
the question receipt. `hgs self --json` shows `person_request`.

**Not passed on.** No environment variable, flag, file or `--agent` field
carries the token. A turn started by a parent's send or a hand-out has none.
General forwarding to a peer (F1) stays refused until S6. The narrow
[Windows setup route](desktop-windows-mode.md#owner-requested-setup-from-another-computer)
exports one signed operation to a preconfigured Windows profile. The
destination cannot acquire, delegate or reuse a person turn. The source
serializes the reservation and signature with the end of the turn, then
releases the lock before SSH. The receiver can finish an already signed
operation within its admission window even if the source turn has since ended.

**Limit.** Not a boundary against a same-user agent that writes Zerus state
directly; the same level as today's ancestry checks. It removes accidental use
and leaves evidence. The window gesture stays for decisions made in the window.

## Desktop marks and person turns

A deferred send records a person mark in the transaction that admits the
original. The local Claude and Codex Composer also has direct, verified and
outbox routes. Before offering a message on these routes, the native frontend
requests a separate `PersonComposerInput` permit for the exact CLI input bytes,
request ID, session, run and conversation. The desktop service checks the
current ownership, configuration and epoch. The permit only records an
immutable mark in `desktop_person_marks` (schema 43). The older
`AdvisorComposerInput` operation remains consultation-only.

The service retains up to 4096 marks and prunes entries older than 13 hours
on admission. A missing service, a full ledger or an unknown conversation
leaves the send available without granting authority. A repeated offer cannot
replace an existing mark. A cancelled offer without a receipt grants nothing.
Messages from other sessions, CLI tools, task dispatches, question routes,
recovery and timers do not receive Composer permits.

The main prompt hook binds a mark once, within 12 hours of admission, outside
a running tool call. Its text must match the pending receipt, whose session,
run, conversation, digest and submission time must agree with the admission.
A later input, answer, run or conversation change ends that turn. Each use
checks the live turn again and requires a submitted receipt with independent
native evidence for the same input.

- Claude must have observed the typed transcript row. Its recorded
  `native_input.prompt_id` must match the prompt hook.
- Codex must have observed a new turn at Enter. The terminal receipt's
  `codex_terminal_turn_id` must match the prompt hook. A busy append or queue
  receipt cannot establish this proof.
- Kimi has no equivalent delivery witness for person commands. An uncertain
  outcome never authorizes a command.

Linux supports deferred and direct paths in service mode. On macOS the local
Composer can use the direct permit in service mode while the deferred writer
remains fenced. Windows can record direct Composer marks. The transcribed
voice path below only grants authority on Linux and macOS. A task or Advisor refusal
applies to that operation. Archive and terminate follow their own checks and
the person's instructions in `hgs guide stop`.

### Sending a separate request while an agent is working

For a local Claude or single-thread Codex session, open the arrow next to
**Send** in Activity and choose **Send as a new turn**. Use this for a separate
instruction that should reach the agent after its current work. Ordinary
**Send** still allows steering. The new choice applies to one draft, including
its attachments. Queue shows **Waiting for a new turn** until the original
session is idle and earlier input and questions are clear.

The desktop reserves the original through the same FIFO. The host checks
the current run, conversation and idle state again under the input lock.
Losing the capability leaves the message in Zerus. Older desktops cannot
dispatch a queue containing this choice. For expired Claude context, send
with full history or clear context and review the draft. Compact and send
uses a different admission path and is unavailable for this choice.

The choice controls timing only. A queued draft, a reply to a question,
a steer and an uncertain delivery cannot establish or extend a person
turn. The same Composer mark, terminal delivery proof and matching native
prompt hook are still required.

### Clarifying Windows service setup

A person can clarify a Windows setup request in the same live Codex turn
from the local desktop, even during a tool call. Sending the clarification
still ends the general person request. `hgs self --json` then shows no
`person_request`. Only `desktop windows-setup apply` can continue on the
original request, with its original expiry and remaining one-use actions.

The opening needs a verified new terminal turn. Each clarification needs
its own desktop mark, exact terminal receipt and main prompt hook on that
turn. The sending process must also observe the active turn start and the
first matching user item across Enter in the same held Codex rollout. This
observation is limited to two seconds. Activity grouping, deferred matches
and native queue membership grant nothing. An unrelated input, an answer,
a missing witness, a stopped turn or a change of identity breaks the chain.

Signing checks both the opening and the latest clarification again.
A clarification arriving during review requires a fresh check before
signing. The first signed action pins the computer, profile and configuration.
An original used directly for several computers cannot continue after a
clarification. An action already reserved stays spent, even on a lost reply.

### Transcribed voice in Activity

The local window marks the original standalone voice submission for Claude
or Codex. The worker must see the exact recognition job missing, upload the
same recording once, observe its acceptance and receive the matching complete
transcript. Only that worker can bind the original mark to a new terminal
receipt. The same prompt and native delivery checks as for typed input apply.

An unconfirmed upload, recovered job, edited or shortened transcript, combined
message or direct audio turn without a witnessed transcript grants no authority.
Delivery can still succeed. Keep the original and inspect the receipt before
considering another send.

## Local answers and settings

On a proven person turn, the agent can use the normal local `hgs answer`
for a Codex sandbox setup or Kimi cache choice, and `hgs question-routing`
for a child's switch. The caller must retain the original turn and target
through admission. A new question, a changed session or a stale revision
requires a fresh assessment. The existing limited launcher choice for Kimi
remains independent. Ordinary forwarding confers no person authority.

For desktop settings on Linux and macOS, use the bundled CLI and service.
Check `hgs self --json` for a current `person_request`. Only apply the specific
change the person asked for. A review is read-only and requires no click.
For example, to turn off global question routing, put one typed request with
a fresh UUID into a private file.

```json
{"op":"question_routes","request_id":"3deac50f-1f39-4a2b-84e6-be3c052f057c","enabled":false}
```

```sh
hgs desktop owner-action review --json < request.json
hgs desktop owner-action apply --review "$review" --json < request.json
```

Inspect the machine, operation and current value before using the returned
`review` digest. Keep the request unchanged. The service rechecks its epoch,
configuration, ownership, relevant state and original CLI at admission. The
private reservation binds one operation per person message and destination,
separately for each child latch. Inspect the nested `result` and the current
state. A timeout may already have consumed the reservation. Never retry an
uncertain action automatically.

The [list of supported settings and peer protocol](desktop-owner-controller.md)
also covers the local operations. Rearm requires a paused background service
and a running verified Service-mode window. A service rearm cannot select
another mode. Cache execution still needs the exact preparation. Foreground
observations, forced program cleanup and keyless input release are outside
this interface. The protocol accepts no shell commands, forwarded approvals
or reusable window permits. The separate [Windows setup protocol](desktop-windows-mode.md#owner-requested-setup-from-another-computer)
does not grant general settings access.

## S3 as built (Teams)

Teams accepts the window permit, a verified local person terminal, or a local
session with a live `PersonRequest`. Request-bound writes keep their normal
operation, revision and request UUID checks. The writer waits for the state
lock only after taking its Teams or catalog writer custody, then checks the
original person request again before recording a receipt or making a change.
It keeps the state lock through commit. First-time creation stages the data
privately and publishes the store only under that lock. If an existing store
needs a migration, open Teams in the Zerus window first.

Teams operation receipts and journal entries record `agent_request` with
the exact request and session identity. Catalog edits record the same actor in
their receipts. Preview records the latest request before changing the marker.
Only session commands with their own live proof can use this path. Other inputs
revoke that authority and forwarded commands carry none.

## After each slice

| # | After |
|---|---|
| T1, T2, M8, F3, T6 | kept |
| T3-T5, T7, T9, T8 | accept `PersonRequest` (S2); replaces S2b |
| M1-M7 | the same writers admit the window permit or `PersonRequest`; the CLI front door admits the person's own terminal outside agents, as for tasks (decision 3), and a proven Session holding a `PersonRequest` (S3) |
| M9 | Codex hook trust of Zerus-created team worktrees joins `confirm_trust` (decision 4, `zerus-f67qp`) |
| A1-A3 | accept `PersonRequest` (S4) |
| F1 | S6 (the request must cross SSH and be re-verified) |
| F2, D | CLI routes under `PersonRequest` (S5), turning automatic approvals on included (decision 2); Terminate+Remove other-program stop and keyless input release stay window-only |
| I1, I3-I5, I8 | text changed in S0 |
| I2, I7 | text changes with S2; I6 with S3 |

`zerus-63rru.31.4` (S2b) and `zerus-63rru.31.1` are superseded. The rest of
`zerus-63rru.31` becomes "window permit or `PersonRequest`" at the same writers.

## Slices

Sizes: S < 300, M 300-1000, L > 1000 changed lines.

1. S0, text (S): AGENTS.md, CLAUDE.md, `hgs guide` index, tasks, launch and
   stop, and `docs/reference.md`; this file.
2. S1, desktop mark and person turn (M): Linux, local sessions; tests through
   the real deferred-send and hook writers. macOS and Windows write no mark
   (see Platforms), so the person's own message lets no agent act there; a
   refusal says so on those platforms.
3. S1c, macOS mark for the window's direct send (M), `zerus-uav2j`.
4. S2, tasks (S): T3-T5, T7-T9 with history fields; I2 and I7 text.
5. S3, Teams (M): writers, front door (the person's terminal and
   `PersonRequest`), preview, catalog, template; I6 text; closes
   `zerus-63rru.31`.
6. S1b, phone mark (S-M).
7. S4, answers (S).
8. S5, window-only settings, automatic approvals included (M).
9. S6, remote (L).

## Owner decisions (2026-11-18)

1. A person turn lasts until anyone else's input reaches the session, at most
   12 hours.
2. An agent may turn automatic tool approvals on at the person's request (S5;
   window-only until then).
3. The person's own terminal outside agents acts as the person for Teams again,
   as for tasks (S3).
4. Codex hook trust of Zerus-created team worktrees joins the `confirm_trust`
   standing confirmation (`zerus-f67qp`).
