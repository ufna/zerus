# Revision desk

Send a short text to a reviewer. If they request changes, ask the
producer to revise it and send the new text to the same reviewer.
When the reviewer approves a copy, compare the file with the exact bytes
they received. A difference lets you request a fresh review.

The local Wasm example decides the steps and interprets the replies.
Zerus checks both sessions and compares bytes. Each send requires a
separate action and desktop confirmation.

For Git, choose [embedded text or a local reference](git-review.md)
before building. A reference requires a different guest build and a reviewer
with independent access to the same repository. The optional companion
checks the selected mode and can prepare a result ref on explicit request.
Zerus never executes the companion.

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
changed copies in either review round and invalid event sequences.

## Install on Linux

Use the [resident services preview](../../docs/resident-services.md)
with the background service running. Check for `supported: true` and
the `secondary`, `snapshot` and `compare` grants in
`hgs extension resident --describe`. If an earlier Revision desk
is installed, finish your work, revoke it and retire it before installing
this module. An old approval cannot prove a comparison.

Set `REVIEWER` and `PRODUCER` to distinct local Codex sessions with
established conversations. Use disposable work and make sure both can
run the installed `hgs`. Only the producer needs the working file.
Keep the same shell for this command and the build above.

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
            "session.send.text.review/1":true,"session.reply.compare/1":true,
            "session.reply/1":true,"session.send.secondary.review/1":$producer}}' |
  hgs extension resident
```

## Try a revision

Open **Services → Revision desk**. If the service is missing, refresh
**Settings → Extensions → More → Local services**. When both sessions
are idle, choose the available action. For each review, use
**Send with text file…** to select a UTF-8 file of up to 1,024 bytes.
Check the recipient, contents and digest in the
[native confirmation](../../docs/resident-services.md#send-a-text-snapshot).
The sent text becomes part of the recipient's session input.

| Action | Recipient | Reply 1 | Reply 2 |
| --- | --- | --- | --- |
| Request review | Reviewer | Compare the file | Changes requested |
| Request changes | Producer | Ready for another review | Blocked, end |
| Request another review | Reviewer | Compare the file | Changes requested, end |

Zerus appends `hgs extension resident reply REQUEST_UUID CODE` to each
message, filling in a new request UUID. The selected agent runs that
command with its own UUID and replaces `CODE` with the number in the table.
An idle session can still owe a reply. A reply alone never sends another
message.

Try the changed-copy case with a disposable `seats.txt`.

1. Send a file with `North 18`, `South 42` and `Total 59` on separate
   lines. The reviewer can request changes with code 2.
2. Share feedback with the producer directly or attach a text file when
   requesting changes. For example, ask them to fix the total in
   `seats.txt`. After their ready reply, send the corrected file with
   `Total 60` for another review.
3. Change the total to 61. After the reviewer's code 1, the guest still
   shows **Awaiting result**. Select **Compare file…**, choose the
   producer's file again and confirm the difference. Cancelling leaves
   the reply available for comparison.
4. Both views show **Changed**. Once both sessions are idle you can
   request a fresh review at the same step. It gets a new request UUID.
   A confirmed match for that new request gives **Approved for sent copy**.
5. Change the producer's total again, to 62. Choose **Save matching copy…**
   in Zerus and select an empty folder. Confirm the filename. The copy
   still contains 61. Verify its SHA-256 against the receipt before using
   it. Saving to the same folder again leaves the existing file intact.

The approval covers only the sent bytes. Choosing an older copy can
match even if the producer's file has changed. Check the file you pick
and compare the receipt digest before using the result. The guest cannot
read files, identify a checkout or verify any later edits.

**Refused**, **Unknown** and **Unsupported reply** end the example.
Inspect the actual session after an unknown outcome. Never resubmit the
message to recover a missing reply. If either original agent is replaced,
revoke and retire the service before installing with a new pair.

## Adapt the workflow

[desk.c](desk.c) assigns the reviewer to `primary` and the producer to
`secondary`. Event 7 supplies exactly two status bytes in that order.
The guest requests no additional observations. Actions 1, 2 and 3 emit a
send intent with the selected slot. Receipt event 3 records delivery.

Only actions 1 and 3 set `"compare":1`. Zerus holds that specific reply
until comparison. A match releases event 8 with code 1. A difference
delivers event 9 with value 0 instead and leaves the stage unchanged.
Other replies, including the producer's ready code, go directly to event 8.
Each receipt, reply or difference clears sampled statuses until the next
snapshot. The six saved digits encode format `02`, two statuses, the
current stage and its progress.
