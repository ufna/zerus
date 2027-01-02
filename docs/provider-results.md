# Results from managed workers

A trusted operator can collect a number from a running Codex, Claude
or Kimi Code process on Linux or macOS. No chat needs to be available to receive it.
A provider can stop before the result arrives and read the original receipt
after restarting. The CLI reports this contract as `provider.result/1` in
`hgs extension provider --describe`. Check the operation version on each
owner independently of the Zerus version.

## What the operator controls

The operator runs the local commands on the worker's computer. For a remote
computer, use its existing authenticated transport, check the selected
computer ID and run its installed CLI there. The extension cannot select
an SSH command. Do not copy the inbox database between owners.

The `grant` command opens an inbox only. The separate
[session authority](provider-sessions.md#owner-protocol) requires explicit
`authorize` enrollment. The operator owns the reviewed package bytes,
installation generation, project identity, allowed accounts and worker
launch records. The CLI records the operator's declarations. It cannot
establish who reviewed those bytes or prove dispatch from a message hash.
Session launch, input and any checkout or build need their own authority.
Never use a receipt to authorize a session operation. No resident permission
has changed.

Keep control keys on the trusted side. Only a ticket and the work item go
to the assigned worker. Never include a key in a prompt, argument, log,
source checkout or guest environment. Another program with unrestricted
access to the user's files could change the store. Run only trusted
operators and isolate guests from that account. The process check proves
origin at the time of submission. It cannot attest to the calculation
or distinguish a tool from other descendants of that same agent.

## Send one request and recover its result

Pass a single JSON object of at most 4096 bytes on standard input to
`hgs extension provider OP --json`, except for origin discovery. Require
exit code zero and a complete JSON response. Use fresh canonical lowercase
UUIDs, lower-case hexadecimal SHA-256 and unsigned 32-bit integer results.

1. Choose a stable project UUID and a fresh installation generation UUID.
   Hash the approved provider file. Generate a random UUIDv4 key and save
   the complete grant request privately before issuing it. Use a distinct
   control key at each owner. For example, the following Python expression
   builds a request for an already reviewed file, project and generation.

   ```python
   import hashlib, time, uuid
   scope = dict(package="demo.queue", sha256=hashlib.sha256(program).hexdigest(),
                project=project, generation=generation, key=str(uuid.uuid4()),
                expires=int(time.time()) + 3600, limit=100)
   ```

   `grant` returns `grant`, `key` and `owner`. Compare the owner UUID against
   the reviewed computer. An identical request with the original key can
   recover a lost reply on the original active store without renewing it.
   Without a supplied key the CLI generates one and restricts the lifetime
   to 24 hours. Losing that reply loses control until expiry. The exclusive
   deadline is in Unix seconds. The limit covers 1 to 10,000 registrations
   over the grant lifetime. A new generation requires closure of the old one.
   Do not recreate a missing store to resolve uncertain work.

2. Use `hgs extension provider origin NAME --json` on a fresh, live session
   started with `--new --launch-id UUID`. A fresh Codex may need an authorized
   bootstrap turn before a conversation UUID exists. A separately authorized
   [session operator](provider-sessions.md#owner-protocol) can send the first
   job through its own launch slot. Ordinary inboxes always require an
   established conversation. For Kimi Code use an
   [existing session](provider-sessions.md#use-an-existing-session).
   Keep the full native `session_<uuid>` conversation ID including the
   prefix listed under `conversationPrefixes.kimi` in `--describe`.
   Compare the returned
   machine, session, launch, run and conversation against the original
   launch record. Save the whole object. Missing or ambiguous names,
   legacy launches without birth pins, resumed sessions and sessions without
   established machine identity cannot be enrolled.

3. Generate a fresh request UUID. Hash the exact immutable work item before
   adding routing metadata. Save this lookup and its complete origin
   alongside the original work item in the operator journal.

   ```python
   lookup = dict(grant=issued["grant"], key=issued["key"],
                 request=str(uuid.uuid4()), input_sha256=hashlib.sha256(work).hexdigest())
   registration = dict(lookup, origin=origin)
   ```

   `expect` takes the registration and returns `ticket`. Identical
   registrations recover the same ticket while the original worker and
   scope remain available. After a rename, refresh the origin using the
   current name and compare all other identity fields to the saved origin.
   A launch may have one outstanding registration
   per grant. A ticket does not prove that the worker received the work.
   Persist a dispatch reservation before delivering it through an approved
   channel. On uncertain delivery, reconcile separately and never resend
   work on the strength of a missing result.

4. In the original worker's process tree use `result` with
   `{"ticket":"<issued UUID>","value":42}`. A successful submission returns
   `{"status":"confirmed"}`. Identical authenticated submissions preserve
   the first answer. A conflicting value fails. A local shell with copied
   markers, a replacement worker, a changed conversation or an SSH process
   outside the original tree cannot submit. A genuine rename preserves the
   binding. Tools need access to the owner state and native process metadata.
   A sandbox that hides them must stop on refusal.

5. `receipt` takes the saved lookup without origin. Read it before doing any
   subsequent work, including after a lost response. Process the original
   value at most once in the provider's own transaction. Only
   `status: confirmed` with `active: true` can advance the provider.
   `waiting` means pending and `absent` means no registration was found.
   Neither means failed delivery. An inactive receipt is history only.
   An operator may translate its own values into the
   [provider SDK](provider-sdk.md) result codes 1 through 255. Zerus
   assigns no business meaning to a number.

6. To retire one unresolved request, send the exact lookup to `abandon`.
   This is terminal, frees the launch slot and does not restore budget.
   It cannot erase an accepted answer. Use a new request ID for new work.
   To close the entire inbox use `revoke` with only `grant` and `key`.
   Wait for `revoked` from every owner before declaring closure.
   Registration, abandonment, result and revocation serialize in the
   owner's transaction. The first valid late value is kept separately for
   investigation. It cannot advance a provider. Revocation does not stop
   processes, cancel a sent message or undo an accepted answer.

Database errors, timeouts, lost responses and conflicting data require
reconciliation. The private store is under `provider-inbox-v1` in the
session state directory. Keep current backups together with the control
journal. A restored or missing store requires independent operator review.
Reads use exact indexed requests. The store retains history across restarts.

## Optional result text

`hgs extension provider --describe` lists the optional fields and
`sessionAuthority.resultTextBytes`. A trusted operator may add
`"result_text_bytes":384` to an individual `expect` request, including
on a result-only inbox. The operator chooses the format per ticket. The
owner grant itself does not contain a separate permission for notes.
Check the exact `result_text_bytes` echo before giving the ticket to
the worker. A different choice for the same request conflicts.

For that ticket only, `result` may include `"text":"Expected 42 on line 1"`
alongside the required `value`. Omit the field for a numeric answer.
Use one trimmed line of 1–384 UTF-8 bytes. Letters, marks, numbers,
punctuation and symbols assigned by Unicode 13 and ordinary spaces are
accepted. The ticket UUID itself, control characters, empty strings and
null are refused. Keep secrets and private data out of notes.

The number and exact optional string settle together. Changing, adding
or omitting previously supplied text on a retry conflicts. Read `text`
only from an active confirmed receipt. Late replies cannot supply text
to the operator. Revocation hides the note on subsequent lookups.
Previously collected copies and the owner's stored answer can persist.
The operator can pass the content to other agents. Treat it as untrusted.
It conveys no new authority. Older numeric tickets keep their original
format. Avoid downgrading the owner with opt-in tickets outstanding.

## Document tickets

Check for `sessionAuthority.documentBytes` equal to 65536. The trusted
operator can include `document` and/or `result_document_bytes:65536` in
`expect`. A document assignment also works with a short result note.
Choose only one reply format per ticket. Check the exact
`document_sha256` and/or `result_document_bytes` echoes before sending.
Hashes are lowercase SHA-256 of the UTF-8 bytes without normalization.
Changing an option or an assignment on the same request conflicts.

The worker receives a short instruction containing the ticket. For an
assignment, run `hgs extension provider assignment --json` with
`{"ticket":"<uuid>"}` on stdin. The command returns `document` and
`document_sha256`. Check the digest from the instruction. Only the bound
worker can read a pending assignment after the owner has admitted the send.
An ordinary result-only ticket cannot retrieve an assignment.

The worker may add a `document` string to the numeric `result` submission
if requested. The same text rules apply in both directions. Use 1 to
65,536 UTF-8 bytes with tabs and line breaks allowed. Avoid invisible
formatting and other controls. Never include a ticket or secrets. The
owner binds the document to the integer in one transaction. An active
confirmed receipt returns both `document` and `document_sha256` if present.
Late and revoked answers never disclose documents to a new lookup.
The host cannot recall copies already read.

## Qualification

Run with a private test binary and tmux. The agents are local scripted
processes. They use no model credentials. Set `ZERUS_TEST_BWRAP=1` to
confine the two provider modules on Linux.

```sh
cargo build --locked --bin hgs
cargo test --locked --bin hgs -- extension_tools::provider:: state::provider_origin::
HGS_TEST_BIN="${CARGO_TARGET_DIR:-target}/debug/hgs" python3 -B tests/test_provider_result_native.py -v
```

The [release criteria](extension-provider-qualification.md) also require
independently authorized actions and a desktop without built-in dependencies.
Receiving results alone does not meet those criteria.
