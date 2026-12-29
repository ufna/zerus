# Resident services v1

A local preview for x86-64 and arm64 Linux. One independent WebAssembly
service can observe up to four selected local Codex runs, save private state, set a
timer, render two views and propose a message, a blank local Codex
session or an interruption of the current turn. The installed desktop asks
for confirmation of each effect. The [author lab](extension-service-lab.md)
uses the same guest ABI with a simulated recipient and completely separate
data. Try that first.

## Local development

Use matching Zerus user installations in `~/.local/bin` and the desktop
service in background mode. The service must actually be running. A
passive installation leaves modules paused. This preview does not change
the computer's service settings. Other operating systems can query
`hgs extension resident --describe` and see `supported: false`.

Choose an expendable local session with an established Codex conversation.
Use trusted source for the module. The local operator grants access on
installation. The digest pins those bytes. Local IDs carry no marketplace
publisher assurance. Anyone able to change the entire user's installation
or profile is outside this trust boundary.

```sh
hgs extension resident --describe
hgs extension service --describe
sh examples/shift-service/build.sh "$PWD/shift.wasm"
# Set SESSION to the exact local session you chose.
target=$(hgs inspect "$SESSION" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
  {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}')
jq -n --argjson target "$target" --arg module "$PWD/shift.wasm" \
  --arg sha256 "$(sha256sum shift.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"shift.desk",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":true}}' |
  hgs extension resident
printf '%s\n' '{"op":"list"}' | hgs extension resident
```

Open **Settings → Extensions → More → Local services**, then refresh.
The Services button appears in the sidebar with installed services. The
session tab matches the local name, session UUID, run and conversation.
The native app renders the guest's labels as text. It owns effect review,
outcome status and revocation. Guest UI actions carry a number from the
current view. A guest can choose a separately granted recipient slot.
It cannot supply a session identity, collect transcripts, issue commands
or draw its own confirmation.

Shift Desk prepares a brief when idle. **Pause** on its page suspends the
guest workflow. **Resume** on its session tab resumes it. Review the
proposal in Zerus. Closing the native dialog leaves it pending. **Decline**
delivers a refusal to the module. Shift Desk then offers one explicit
retry. Its task graph, stage runs and retry limit are entirely in
[shift.c](../examples/shift-service/shift.c).

## Observe a set of sessions

Use the [Relay desk walkthrough](../examples/relay-desk) to coordinate
two local sessions. The guest assigns roles, records the handoff, tracks
two possible delivery attempts and offers two final decisions. A person
checks the work and reads the review. An action can also come from a CLI
caller. Neither a submitted message nor an idle session proves completion.

Check `observationSet` in `hgs extension resident --describe`. Keep the
ordinary `target` and add `session.observe.set/1` to `grants` alongside
`session.observe/1: true` and the required `session.send.review/1` boolean.

* The value is an ordered array of one to three additional target objects.
  Supply the same four fields as `target`. Each field must be distinct
  across all runs. The installation fixes the order. The extra runs are
  read-only. This mode excludes start, worktree, follow, follow message
  and interrupt. Omit both the set and the secondary grant for the
  original single-run protocol.
* Snapshot event 7 replaces status event 1. Its value is the total run
  count N, from 2 to 4. After the 16-byte header and the private state,
  read N bytes in order, primary first (1 idle, 2 busy, 3 offline). The
  header's state length excludes those bytes. Replace the whole projection
  on each snapshot. Other frames are unchanged. The guest receives no
  names, IDs, transcripts, commits or task data from these observations.
* The desktop and CLI show the primary plus an ordered `watch` list of
  `{target,status}` pairs. Without the secondary grant, only an explicit
  action may propose a send to the idle primary. All peers must be online.
  The guest decides whether a busy peer is acceptable. Native review binds
  the ordered set and the single recipient. A detected status change or
  supervisor restart before admission invalidates the proposal. Once
  admitted, the original writer checks the sampled context again before
  input. Lost confirmation can leave an unknown outcome. Never replay it.
* Samples are sequential. A change between checks can go unnoticed.
  Before downgrading, revoke and retire services that use this grant.
  An older reader can refuse the entire list on an unfamiliar record.

## Receive one reply to a reviewed message

The [Review loop example](../examples/review-loop) uses a reply from the
selected recipient for each of two possible review rounds. The host
transports a number. Only the guest assigns meaning to it.

1. Discover `reply` in `hgs extension resident --describe`. Add
   `"session.reply/1":true` alongside `session.observe/1` and
   `session.send.review/1`, both true. An observation set is optional.
   The reply grant excludes start, follow, worktree and interrupt.
   Without the grant, the message and guest protocol stay unchanged.
2. From an explicit action with an idle primary, propose a normal send
   with at most 400 bytes of text. Explain the codes in the message.
   Zerus appends ` Reply using hgs extension resident reply REQUEST_UUID CODE`
   with the real UUID and a literal CODE placeholder. The native dialog
   covers the exact text, one recipient and permission to return a code.
3. Only after the message is submitted, run that command from the
   original local Codex process tree. Keep the exact lowercase UUID.
   Replace CODE with an ASCII decimal integer from 1 to 65535 without
   sign or leading zeros. Success returns `{"accepted":true}`. Failure
   exits nonzero. The UUID locates a request. Knowing the UUID and copying
   the session environment alone cannot authorize a reply.
4. On event 8 the value is the code. There is no tail. The guest may
   update state, views and its timer. It cannot emit an intent in this
   event. Be ready for a reply immediately after the submission receipt,
   even before a new status sample. A fresh snapshot follows the reply.
   A busy or idle observation and a Stop event carry no decision.

The CLI and desktop expose `reply:true` and, after release, `replyCode`
for the last submitted message. Normally the code, new private state and
views commit together. A [comparison](#compare-a-reply-with-the-sent-copy)
can delay or replace that event. The original sender may repeat the same command after
an uncertain acknowledgement while the request is current. An identical
reply succeeds without invoking the guest again. A different code, a new
pending proposal, an unknown delivery, changed launch, revocation or
reinstallation closes the old route. Never repeat the original message to
recover a reply. On `busy` or `stale`, retry only the exact reply. A new
response requires the background service. Wait for it on `paused`.

The host checks the accepted journal row, installation generation, module
digest, ordered scope, exact target and the original agent and supervisor
process identities. It rechecks the local process ancestry after evaluating
the guest. A process launched by the agent can speak for that agent.
This proves neither model authorship nor the quality of the work. The
guest receives no transcript or free-form answer through this channel.
As with other preview grants, revoke and retire these installations before
reverting to an older reader.

## Choose between two recipients

[Revision desk](../examples/revision-desk) asks the first participant for
a review, the second for changes and the first for a final check. The
module decides which action to offer after each answer. It never sees the
review comments. Share them directly or [add a text snapshot](#send-a-text-snapshot)
to the reviewed request.

1. Discover `secondary` in `hgs extension resident --describe`. Keep the
   primary `target`. In addition to the three grants above, set
   `session.send.secondary.review/1` to a second complete target object.
   The names, session IDs, run IDs and conversation IDs must be distinct.
   The host pins both agent and supervisor launches at installation.
   Replacing either process requires a fresh installation. An optional
   `session.observe.set/1` may contain at most two other, read-only runs.
2. Expect snapshot event 7 even without an observation set. The first
   two bytes after state are the primary and secondary statuses, followed
   by the read-only statuses in install order. Both recipients must be
   idle to send. A read-only session can be busy, but must be online.
3. Emit a send intent only from an explicit action. Include
   `"recipient":"primary"` or `"recipient":"secondary"`. The selector is
   mandatory with this grant and forbidden without it. A name, index,
   missing field or unknown slot never redirects a send. For example,
   an intent can be
   `{"kind":"send","recipient":"secondary","text":"Check capacity. Use 1 for full or 2 for available."}`.
4. The primary owns the tab. The CLI list shows the second run as
   `secondary: {target,status}` separately from `watch`. Read the selector
   on each of `pending` and `last` independently. A visible `replyCode`
   belongs to `last`, even while a new message awaits confirmation.
   A pending proposal closes the previous response route.
5. The native dialog identifies the single destination for this message.
   The other participant cannot answer it. The writer rechecks the
   selected process, the counterpart and any read-only peers. Recovery
   checks the terminal receipt of the recorded destination. Each new
   request needs a new action and confirmation, including a return to the
   first recipient. No automatic replay or forwarding is available.

This grant cannot be combined with start, follow, worktree or interrupt.
Retire installations using it before downgrading. Older binaries may
refuse a registry containing unknown fields.

## Send a text snapshot

A person can include a short document in a pending message. For example,
the reviewer can record a discrepancy in a text file. The person chooses
that file when sending the request for changes to the producer. This works
with one recipient or with two, without a shared folder or Git repository.

1. Check `snapshot` and `supported` in `hgs extension resident --describe`.
   Add `"session.send.text.review/1":true` to the installation grants.
   This option requires `session.reply/1` and its prerequisites. Existing
   installations keep their permissions. Retire the preview installation
   before downgrading to a reader that does not understand these fields.
2. Propose a normal send. The guest supplies no file, path, digest or
   extra intent fields. The desktop and CLI list show `snapshot:true`
   on eligible services. The ordinary send still works without a file.
3. Choose **Send with text file…**. Select one nonempty local regular
   UTF-8 file of up to 1,024 bytes. Avoid links, invisible formatting,
   terminal controls and a byte order mark. The picker rejects empty
   or whitespace-only content. The native reader requires Linux
   `openat2` with `RESOLVE_NO_SYMLINKS` and access to `/proc/self/fd`.
   Review the recipient, message, contents and SHA-256. Open **Details**
   to check the exact JSON-quoted text before sending. Newlines and tabs are
   escaped to keep the terminal input on one line. The digest covers
   the original bytes, including line endings. A changed or replaced
   source at the final file check requires a fresh selection. The writer
   uses only the approved copy. Cancel leaves the proposal available.
4. An accepted send carries `last.snapshotSha256` while it is the latest
   receipt. The service journal binds the original proposal, the document
   digest and the complete delivery digest. After interruption the host
   can settle the reserved send against the original terminal receipt.
   A missing or inconsistent receipt after uncertain delivery never
   causes a resend. Inspect the recipient session if the outcome is unknown.

**Data sharing.** The text becomes part of the selected agent's input,
including its normal receipt and session history. Its configured provider
may receive it. Review documents for sensitive data and untrusted
instructions. The file name and path are omitted. The guest still sees
only its ordinary delivery outcome and numeric reply. It cannot browse
files, read the selected bytes or tell whether the person added a copy.
A receipt identifies what Zerus submitted. It cannot establish that the
recipient followed the instructions or reviewed a particular Git commit.

## Compare a reply with the sent copy

Use this when a reply would authorize a decision about particular text.
For example, the reviewer received a copy with a total of 60. The producer
then changed the total to 61. The reviewer can still answer, but the
extension must ask for a new review if the selected result has changed.

1. Discover `compare` in `hgs extension resident --describe`. In addition
   to all [text snapshot](#send-a-text-snapshot) grants, opt in with
   `"session.reply.compare/1":true`. Retire these installations before
   downgrading. Older readers can refuse unknown fields.
2. On an explicit action, name one integer from 1 to 65535 in the send
   intent. Only the guest assigns meaning to that number.

   ```json
   {"kind":"send","recipient":"primary","compare":1,"text":"Review the included text. Use code 1 to approve this copy or 2 to request changes."}
   ```

   Omit `recipient` for a single target. The person must select a text
   file to send. Omitting `compare` preserves ordinary send and reply
   behavior, including the option to send without a file.
3. Use `pending.compare` before delivery. After submission, use
   `last.compare`, `last.snapshotSha256`, `last.token` and `last.comparison`.
   A successful reply command acknowledges durable receipt. The module
   may still be waiting for a comparison.

| Comparison | What the extension receives |
|---|---|
| `waiting` | No reply yet. |
| `held` | The designated code arrived. No reply event or visible `replyCode` yet. |
| `skipped` | Another code arrived. Ordinary event 8 carries it immediately. |
| `matched` | The selected bytes matched. Event 8 carries the original code once. |
| `changed` | The selected bytes differed. Event 9 has value 0, no tail and no code. |

While waiting or held, no new action can replace the request. With the
service running and the original launches still present, choose **Compare
file…** and select the result again. Check the recipient, sent digest and
comparison before confirming. Cancel if you picked the wrong file.
The host reads at most 1,025 bytes. An empty, binary or larger regular
file differs. A link, read error or change during confirmation leaves
the reply unresolved. The local desktop and CLI handle these bytes in
memory. Neither the guest nor either session receives this selection.

The host commits the disposition, deduplication record, guest state
and views together. Both events forbid effects. After a difference,
[Revision desk](../examples/revision-desk) offers another request with a
new token and fresh confirmation. On uncertainty, reload the latest
receipt before acting. Reopening the dialog is safe only while still held.
The original reply value and disposition remain private in a bounded
local record for each compared response, even after the visible receipt
changes. Revocation prevents release.

An exact match concerns just the two selected copies. Selecting an old
copy can match even when a different file has moved on. A subsequent edit
does not inherit the decision. There is no folder access, continuous
monitoring, proof of human inspection or permission to apply a change.

## Save a matching copy

After a match, choose **Save matching copy…** on the service page or its
session tab. Pick a local folder, check the destination, recipient and
SHA-256, then confirm **Save copy**. Zerus creates a private file named
`zerus-<sha256>.txt`. The text comes from the original submission receipt.
Editing or deleting the file selected earlier cannot change the saved
bytes. The guest defines what the reply means. A match establishes only
byte equality.

* The active service must still have that exact match as its latest
  receipt, with no pending request. A missing original receipt, changed
  proof or revoked installation blocks the save. The recipient can be
  offline. Saving never contacts either session.
* Use an existing Linux folder without symbolic links. The filesystem
  must support unnamed temporary files and hard links. If the name is
  taken, choose another folder. Zerus never replaces a file or follows
  a destination link. Cancellation before confirmation writes nothing.
* If the result is unknown, check the folder before trying again. A
  complete file may already be present. Zerus never retries a save.
  A consumer should hash the bytes it actually uses and compare them
  with the receipt digest. The saved file can change later.

Tools can discover `export.nativeOnly` in `hgs extension resident
--describe`. This is a desktop action. No new grant, command for guests
or event is required. The renderer supplies only the pin and receipt token.
The host keeps the selected folder and text out of the service database.
It checks the accepted send, original terminal receipt and recorded
comparison, including the release code. It stages the complete text with
mode 0600, syncs it, serializes the final no-replace link with revocation,
then syncs the directory. Earlier revocation blocks the link. Later
revocation leaves the person's file alone.

## Check a match from an independent tool

Use `list` to display a service. To act on a match outside Zerus, make
a fresh read of the evidence. A list can still show a historical match
after a private receipt has disappeared.

1. Check `supported` and `verifyMatch.readOnly` in
   `hgs extension resident --describe`. Retain the trusted module digest,
   installation generation, recipient identity and request token when
   selecting the request. Recompute the digest of the bytes you will use.
2. Send these fields on stdin. The sample uses shell variables containing
   the original UUIDs and the lower-case SHA-256.

   ```sh
   jq -n --arg generation "$GENERATION" --arg token "$TOKEN" --arg sha256 "$SHA256" \
     '{op:"verify-match",generation:$generation,token:$token,sha256:$sha256}' |
     hgs extension resident
   ```

3. Expect one JSON object with `apiVersion: 1`, `matched: true`, `id`,
   `moduleSha256`, `generation`, `token`, `snapshotSha256`, `recipient`,
   `target` and `replyCode`. Check the original pins and the recipient
   before interpreting the code. A single-recipient service returns
   `null` for the slot. The target still identifies the actual session.
   On failure or an unexpected response, stop. Never fall back to
   `list` or to an old success.

The CLI checks the enabled installation, module bytes, latest accepted
request, code, comparison journal and canonical text in the original
terminal receipt. Pending work, a paused supervisor, damage or a stale
generation blocks verification. The tool receives no file contents.
The query sends nothing and never invokes the guest. It reports a
point-in-time observation. It neither reserves the installation nor
authorizes a later write. Revocation can happen as soon as the read
finishes. See the [small Git review example](../examples/revision-desk/git-review.md).

## Propose a blank session

Build [Session Starter](../examples/session-starter/README.md) independently.
Check `hgs extension resident --describe` for `supported: true` and
`start.grant`. Include the following grants for a start-only installation.

```json
{"session.observe/1":true,"session.send.review/1":false,"session.start.review/1":true}
```

Only an explicit action on an idle run can produce this intent. The
purpose follows the message label limits. Omit the timer for this step.

```json
{"kind":"start","text":"Open a blank Codex session for a second opinion."}
```

By default the host derives the local account and canonical directory from the exact
source run. It checks the live process's working directory and rejects a
different account home or a model server override. The native dialog shows
the purpose, source, tag, account and shared directory. Closing it leaves
the request pending. The grant cannot approve a launch, choose another
folder, create a worktree or transfer control of the new session.

Approval reserves a private launch UUID alongside the complete review
before starting one detached Codex with the account defaults and project
launch scripts disabled. The purpose never becomes a prompt or an argument.
The original helper holds the installation lease and checks directory
identity again before terminal creation. Ordinary sign-in and trust
prompts still apply. The two sessions can edit the same files.

For a start, `pending.start` on the local CLI contains `folder`, `account`,
`tag` and the native `directory` evidence. Treat that evidence as opaque.
Only the desktop can approve. `last.start` is true on its receipt. A
matching launch record supplies `last.session` for the user. Accepted means
creation was observed, even if a trust prompt is still open. Rejection or
a proven refusal before spawn gives refused. The background service can
wait up to five minutes from admission for missing evidence. Conflicts,
a lost durable reservation or unresolved creation give unknown. No restart
or revoke repeats the launch. Revocation does not stop a created session.
The guest gets only the existing receipt code (1 accepted, 2 refused,
3 unknown). The author lab rejects start intents.

## Start in a separate worktree

A reviewer can work on a committed revision while the author keeps editing.
Check `worktree.grant` in `hgs extension resident --describe`. At installation,
include the following permissions to require a separate checkout on every
start from this installation.

```json
{"session.observe/1":true,"session.send.review/1":false,
 "session.start.review/1":true,"session.worktree.review/1":true}
```

The module uses its existing `start` intent. It cannot change placement,
choose a path, branch or revision, copy local edits or request cleanup.
The default stays off for all installations. With the grant enabled there
is no fallback to the source folder. The source must be the root of a
local Git checkout with a commit. Git must report `files` for
`git rev-parse --show-ref-format`. Opening the proposal reads metadata only.

In **Local services**, check the source, destination, account, branch,
full commit and purpose. Confirm **Create worktree and start** only for
a trusted repository. Git can run checkout hooks and configured filters.
Zerus starts a new branch at the reviewed commit in a sibling folder. The
source index, edits and untracked files stay in the original checkout.
The desktop serializes Local services requests during confirmation and
creation. Other desktop features remain available.

For tools, `pending.start.folder` remains the source. Its optional
`worktree` object includes the new `folder`, `branch`, full commit `base`,
`common` Git directory and opaque `commonDirectory` and `parentDirectory`
identities. The desktop retains exact directory values outside JavaScript.
A changed source, reused destination or changed HEAD before approval needs
a fresh proposal. A separate private request ID links the original checkout
receipt to the single launch. A checkout can add up to 315 seconds to
the original five-minute observation window. A late or lost reply never
causes automatic creation or launch.

An accepted or uncertain worktree attempt shows `last.worktree.folder`
and `last.worktree.branch`. On an unknown outcome, inspect both before
taking any further action. Git can have created a branch and partial
files even when the session never started. Revoking or retiring a module
does not delete a checkout or branch. Normal Zerus worktree maintenance
and its ownership checks still apply. Add the separate follow grant below
to offer observation after a successful launch.

## Follow the created conversation

Add `"session.follow.review/1":true` at installation alongside
`"session.start.review/1":true`. Discover the grant in
`hgs extension resident --describe` under `follow`. Enable it only when the
guest understands status event 5. The grant is off by default. Previous
installations keep their single original target.

The most recent accepted blank launch can offer a separate desktop
confirmation. Check `follow.state` on a local list entry.

| State | Meaning |
| --- | --- |
| Missing | No transfer is available. The installation may lack the grant, have a newer proposal, or have lost the original launch evidence. |
| `waiting` | Zerus is waiting for the original process and conversation. The guest still receives only source observations. |
| `ready` | The desktop can review `follow.target` and the current source. Closing the dialog leaves observation unchanged. |
| `active` | `target` is now the created session. Observation of the original has ended. |

Before offering a transfer the background service verifies the local
launch marker, original allocated run and session IDs, directory, account
and confirmed conversation. The wait shares the launch's five-minute
window. A later resume can carry the original launch and session IDs, so
those two fields alone cannot grant access. Older creation records without
`initial_run_id` remain readable for existing workflows and cannot
authorize a transfer. The host checks the launch and reservation again
on review. Any newer proposal replaces the opportunity.

A separate native confirmation switches this installation once. One
revision change replaces the target, withdraws the source's send, start and interrupt permissions,
cancels the old timer and removes old actions and rows. Guest private
state survives. The next sample has a cursor gap. Subsequent status events
use kind 5 with value 1 (idle), 2 (busy) or 3 (offline), including after
restart. Timers, private actions and both views still work. By default,
the guest can only observe the new run. It cannot start another session.
No name, identifier, transcript or folder
crosses the guest boundary. A different run or conversation under the
same name is offline. Revoking the service ends observation and leaves
both sessions running. To change the original scope, review a new installation.

## Propose one message after switching

The [Code review example](../examples/review-service/README.md) opens a
blank session, switches observation and offers a review assignment. Its
WebAssembly code chooses when to offer the action and what to ask. Zerus
owns the destination, the review window and the submission receipt.

Check `followMessage` in `hgs extension resident --describe`. Install with
named grants like these for a reviewer in a separate working folder.

```json
{"session.observe/1":true,"session.send.review/1":false,
 "session.start.review/1":true,"session.worktree.review/1":true,
 "session.follow.review/1":true,"session.follow.message.review/1":true}
```

1. Review the blank launch. Its purpose never becomes a prompt.
2. Check both sessions in the switch dialog. With the new grant, the dialog
   also discloses the right to propose one message. No text is sent.
3. After event 5 reports idle, a user or tool can invoke a guest action.
   The guest can now return one ordinary `send` intent with the exact text
   (one line, at most 512 UTF-8 bytes). A status event or timer cannot
   propose this message. The guest cannot supply a destination.
4. Review the text and recipient in the desktop. Closing the confirmation
   leaves the proposal pending. Declining consumes the opportunity. Only
   confirmation for the current proposal, generation, original run and
   conversation can submit it. Other users of that session can still type
   independently, so this need not be the first message in its history.

For tools, `follow.message: true` identifies this option. While active,
`pending` contains the proposed text and token, if any. Once accepted,
refused or unknown, `last` holds the message receipt and `follow.creation`
holds the previous launch receipt, including any worktree. No second
proposal is possible. The service keeps observing the same run while
enabled. After revocation, a retained `follow.creation` is history only.
If the helper disappears after reservation, the host reconciles the
original once, without retyping the message. A missing reservation settles
as unknown. Inspect the conversation before taking further action.

## Interrupt a working turn

Try [Turn control](../examples/turn-control/README.md) with the optional
`session.interrupt.review/1` grant. Check the `interrupt` field in
`hgs extension resident --describe`. This grant applies only to the
original local Codex run. A switch permanently removes it.

* An eligible turn replaces event kind 1 with kind 6, value 2 (busy).
  Other busy samples, including background work alone, give no authority.
  A change of eligible turn invalidates old actions and produces a cursor
  gap even if the status stayed busy. Guests without the grant keep the
  existing events. The guest receives no turn timestamp.
* Only a current action may return
  `{"kind":"interrupt","text":"Interrupt this turn to revise the request."}`.
  The reason is one line of up to 512 UTF-8 bytes for display. Set
  `wakeMs` to null. A timer or observation cannot request interruption.
* Tools see the exact start marker as a string in `pending.interrupt`
  and later in `last.interrupt`. Preserve its precision. The desktop
  reviews the target, turn and reason separately. A changed turn or run
  invalidates the proposal. Closing the dialog leaves it pending.
  Declining it spends the opportunity for that turn in this installation.
* On confirmation Zerus checks the session, conversation, run, turn,
  process and terminal again. Queued input, a pending question or an
  occupied composer can still prevent delivery. A successful submission
  sends one Escape. The reason never becomes terminal input.
* The background service settles the original receipt. Refresh if the
  proposal is still admitted. Accepted only confirms submission. Check
  the later session status separately. Refusal and acceptance both
  consume this turn's opportunity. Uncertain delivery blocks subsequent
  proposals for the installation. Recovery never sends another Escape.
  Interruption leaves the session open and may leave jobs running.

## API for tools

Send one JSON object per process on stdin, at most 8,192 bytes. Except for
the [verify-match response](#check-a-match-from-an-independent-tool), success
returns `{"entries":[...]}` on stdout, capped at 163,840 bytes including
the newline. Failure exits nonzero. Read the short error code from stderr.
Treat missing or malformed replies as uncertain. Never repeat an effect
on timeout. Retain the exact selected generation when refreshing.

* `install` requires all fields shown above. Observation is mandatory.
  Set `session.send.review/1` to false for an observation-only module.
  The optional `session.reply/1`, `session.start.review/1`, `session.worktree.review/1`,
  `session.follow.review/1`, `session.follow.message.review/1` and
  `session.interrupt.review/1` default to
  false. Placement and follow require start. The one-message grant requires
  follow. Omit unneeded target-valued grants. Use a JSON object for
  grants. Positional arrays are refused.
  Existing message intents without a kind retain their send semantics. If reverting
  to a preview that predates a grant, revoke and retire installations
  using that grant first, including transferred installations. Older readers reject unknown fields in active rows.
  Unknown fields and mismatched targets or digests fail closed.
* `list` returns the ID, digest, target, pin, enabled flag, status, page,
  tab, outstanding proposal, admission flag and last receipt. Guest state
  stays private. Each pin contains a generation UUID and a revision.
* `{"op":"act","pin":PIN,"id":1}` invokes a currently offered action.
  Substitute the actual pin object. `reject`, `revoke` and `retire` take
  only `op` and `pin`. A stale pin cannot change a different revision.
  Revoke stops observation, cancels timers and invalidates uncommitted
  guest work. Retire a revoked service to free its ID. Reinstalling the
  same bytes creates a fresh generation.
* An ordinary CLI client cannot approve. The main window asks the native
  bridge to inspect a pinned proposal. It rereads the destination, exact
  text, token, ID and digest for the native dialog. A fresh installed CLI
  verifies its desktop parent and input socket, current worker, grant and
  target. For sends, the store reserves the token and complete review before the
  dedicated extension input path checks the live run again. Terminal
  commands, pending settings, queues and uncertain readiness block input.
* For sends, accepted means confirmed submission to the terminal. It says nothing
  about whether the model completed. A proven pre-input refusal is
  returned as refused. A missing result after reservation is reconciled
  from the original journal or exact native receipt. An unknown outcome
  prevents further proposals from this generation. Never resend it.

For Git changes, the [Revision desk reference variant](../examples/revision-desk/git-review.md#local-git-reference)
can use the same text channel. A reviewer must already be authorized to read
the repository. The grant never gives the guest or recipient access to Git.

## Execution and storage

One off-actor thread per background runtime samples up to four installations.
It discovers an absent registry every four seconds, samples about once per
second and coalesces timers to a minimum 250 ms interval. Guest work is
serialized. Each call has a separate confined process with the
[lab limits](extension-service-lab.md). Long calls can delay other modules.
No workspace window is required for observation. An unavailable supervisor
leaves the last view marked paused. Revocation remains available.

Only idle, busy or offline is projected. A sampled transition advances the
cursor. A new supervisor and settlement after a pending proposal force a
fresh snapshot with a cursor gap. Intermediate changes between samples can
be missed. The API cannot reconstruct session history. No application
version comparison controls compatibility. The guest export is
`zerus_step_v1`, with independently versioned grants for observation, sends,
replies, a second recipient, turn interruption, starts, worktree placement,
one-way transfer and a single reviewed message after transfer.

The private `resident-services-v1` directory in the local state root holds
the SQLite database and locks. Module, private state, timer and proposal
commit under one generation and revision check. The generation lease
serializes evaluation with admission and settlement. Revocation can
invalidate a running evaluation. An admitted original retains its lease
through terminal input or the original launch child. No other worker retries the effect. The preview
keeps at most 64 total installation records and 4,096 admitted requests.
It refuses new entries at capacity. Retired history survives. No automatic
cleanup, updates, public distribution, migration from the lab, remote
execution, macOS execution or persistent service process for guest code.

## Reproduce the checks

Use a frozen CLI, Python 3.11+, tmux, Clang with wasm32 and wasm-ld. The
fixtures create a private home, scripted Codex and isolated tmux socket.

```sh
cargo build --locked --bin hgs
export HGS_TEST_BIN="${CARGO_TARGET_DIR:-$PWD/target}/debug/hgs"
python3 -B tests/test_resident_service.py -v
ZERUS_RESIDENT_LOAD=1 python3 -B tests/test_resident_load.py -v
ZERUS_RESIDENT_LOAD=relay python3 -B tests/test_resident_load.py -v
# Set ZERUS_RESIDENT_TEST_BIN to the test executable printed by this command.
cargo test --locked --bin hgs --no-run
python3 -B tests/test_resident_input.py -v
python3 -B tests/test_resident_service.py -v
# Also set HGS_CODEX_TEST_BIN to the verified official Codex executable.
python3 -B tests/test_resident_origin_native.py -v
```

The Linux origin test launches official Codex with a keyless loopback
provider. A separate process with copied session markers must fail the
same origin check that succeeds through the recipient's native shell tool.
This tests provenance in isolation. The two-round Review loop test uses
scripted Codex and a real Wasm module to exercise the full reply path.
The Revision desk trial uses separate folders. It changes the producer's
file between delivery and reply, restarts the supervisor with the code
held, confirms a difference and then reviews the new bytes separately.
It then changes the source again, removes the comparison copy and saves
the matched text. A separate consumer verifies the exact bytes it reads.
The trial covers destination replacement, damaged receipts, collisions
and process death immediately before and after the link.

The terminal fixture requires that test executable. It checks the writer
separately from the native dialog, including duplicate submission, target
changes and waiting input. With that binary, the service trial also supplies
test-only consent to create one isolated session and checks recovery after
a background restart. It also reconstructs interrupted settlement with
the original journal and with a lost reservation. The follow trial delays the
provider's session start, verifies the separate confirmation, restarts the
service and substitutes a different run under the same name. It does not automate
a native user gesture. The worktree trials use temporary Git repositories
and the existing test-only direct Git runner for the anchored commands.
They cover local edits, damaged ownership evidence and partial checkout.
The Code review trials use separate source and child input logs, verify
explicit refusal and simulate loss of confirmation after reservation and
loss of the helper reply after delivery.
The Turn control trials cover consecutive busy turns, a pending proposal
across restart, queued input, a surviving background job and one Escape
independently of the later idle observation. Lost approval after admission
settles as unknown without replay.
The opt-in load trial uses 20,000 saved sessions
and one active fixture. In `relay` mode it changes only the second of two
live fixtures, checks the guest tab after each sampled transition and
requires both input logs to stay empty. Report CLI and catalog latency separately. This
trial does not measure 20,000 simultaneous live agents.
