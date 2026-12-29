# Revision desk

Ask a reviewer to check a commit, ask the producer to make changes if
needed, then return to the same reviewer. This local Wasm example owns the
three steps. Zerus verifies who can receive each message and who can answer.
Every step needs an explicit action and a separate desktop confirmation.

## Build and test offline

Use Clang with a wasm32 backend, wasm-ld and Node. From the repository
root, build into a fresh directory.

```sh
desk_dir=$(mktemp -d)
sh examples/revision-desk/build.sh "$desk_dir/desk.wasm"
node examples/revision-desk/test.mjs "$desk_dir/desk.wasm"
```

The test starts a new Wasm instance for each event. It checks all nine
status pairs, both destinations, replies before the next observation,
blocked work, requests for more changes and invalid event sequences.

## Install on Linux

Use the [resident services preview](../../docs/resident-services.md)
with the background service running. Check for `supported: true` and
the `secondary` grant in `hgs extension resident --describe`.

To include a short file with a reviewed send, check `snapshot.grant`
in the same description and add `"session.send.text.review/1":true,`
before `"session.reply/1"` in the install command below. The same
compiled guest works with either set of grants.

Set `REVIEWER` and `PRODUCER` to distinct local Codex sessions with
established conversations. Use disposable work, verify both sessions can
access the intended commit and make sure both can run the installed
`hgs`. Keep the same shell for this command and the build above.

```sh
session_target() {
  hgs inspect "$1" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
    {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}'
}
reviewer=$(session_target "$REVIEWER")
producer=$(session_target "$PRODUCER")
jq -n --argjson target "$reviewer" --argjson producer "$producer" \
  --arg module "$desk_dir/desk.wasm" --arg sha256 "$(sha256sum "$desk_dir/desk.wasm" | cut -d' ' -f1)" \
  '{op:"install",id:"example.revision-desk",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":true,
            "session.reply/1":true,"session.send.secondary.review/1":$producer}}' |
  hgs extension resident
```

## Try a revision

Open **Services → Revision desk**. If the service is missing, refresh
**Settings → Extensions → More → Local services**. When both sessions
are idle, choose the available action. Check the recipient, message and
actual checkout before confirming each send.

| Action | Recipient | Reply 1 | Reply 2 |
| --- | --- | --- | --- |
| Request review | Reviewer | Approved, end | Changes requested |
| Request changes | Producer | Ready for another review | Blocked, end |
| Request another review | Reviewer | Approved, end | Changes requested, end |

Zerus appends `hgs extension resident reply REQUEST_UUID CODE` to each
message, filling in a new request UUID. The selected agent runs that
command with its own UUID and replaces `CODE` with the number in the table.
An idle session can still owe a reply. A reply alone never sends another
message.

When requesting changes, share the comments directly or use
**Send with text file…** if you granted that option. For example, save
`North 18 plus South 42 gives 60. Fix the total in seats.txt.` to a
local text file. Check the recipient, quoted contents and digest in the
[native confirmation](../../docs/resident-services.md#send-a-text-snapshot).
The copy becomes part of the producer's session input.
The guest sees status bytes and numeric replies only. It cannot copy
review comments, inspect files, pin commits or verify that the producer
made a change. Check the revision before sending it back for review.

**Refused**, **Unknown** and **Unsupported reply** end the example.
Inspect the actual session after an unknown outcome. Never resubmit the
message to recover a missing reply. If either original agent is replaced,
revoke and retire the service before installing with a new pair.

## Adapt the workflow

[desk.c](desk.c) assigns the reviewer to `primary` and the producer to
`secondary`. Event 7 supplies exactly two status bytes in that order.
The guest requests no additional observations. Actions 1, 2 and 3 emit a
send intent with the selected slot. Receipt event 3 records delivery.
Reply event 8 supplies a single code. Both events clear sampled statuses
until the next snapshot. The saved six digits encode a two-digit version,
two statuses, the current stage and its progress. The previous outcomes
follow from the only path into that stage.
