# Review loop

Ask a local Codex session to review a commit. If the reviewer requests
changes, inspect the revision and request one more review. Both decisions
come from the reviewer's reply. The guest has no button for entering a
verdict and never sends work automatically.

## Build and test offline

From the repository root, choose a new output file. Use Clang with a
wasm32 backend, wasm-ld and Node.

```sh
sh examples/review-loop/build.sh "$PWD/loop.wasm"
node examples/review-loop/test.mjs "$PWD/loop.wasm"
```

The test uses fresh Wasm instances with simulated events. It checks both
rounds, all nine pairs of session statuses, a reply before the next
snapshot, a reply during work and invalid event sequences. The test
assumes the host has already verified the sender and request.

## Install on Linux

Start the background service and check the [resident
preview](../../docs/resident-services.md). In
`hgs extension resident --describe`, look for `supported: true`,
`session.observe.set/1` and `session.reply/1`.

Set `PRODUCER` and `REVIEWER` to two distinct test sessions on the same
computer, each with an established Codex conversation. Ensure the reviewer
has access to the producer's commit and can run the installed `hgs`.

```sh
session_target() {
  hgs inspect "$1" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
    {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}'
}
reviewer=$(session_target "$REVIEWER")
producer=$(session_target "$PRODUCER")
jq -n --argjson target "$reviewer" --argjson producer "$producer" \
  --arg module "$PWD/loop.wasm" --arg sha256 "$(sha256sum loop.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"example.review-loop",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":true,
            "session.observe.set/1":[$producer],"session.reply/1":true}}' |
  hgs extension resident
```

## Try a review

1. Open **Services → Review loop**. Check the latest commit in the
   reviewer's checkout. When both sessions are idle, choose **Request
   review**. Check the exact recipient and message in Zerus before sending.
2. The guest shows **Awaiting reply** after the message reaches the
   terminal. Zerus appends `hgs extension resident reply REQUEST_UUID CODE`
   to the message with the actual request UUID. The reviewer runs that
   command from its original session, replacing `CODE` with `1` to approve
   or `2` to request changes. Open the reviewer's session for details.
3. **Approved** closes the loop. For **Changes requested**, relay the
   feedback to the producer yourself. Verify the revised commit in the
   reviewer's checkout. Once both sessions are idle, choose **Request
   another review** and confirm the new message. The reviewer must use
   the new request UUID. The page and the reviewer's read-only tab retain
   both results. A second request for changes ends this example.

The guest can only observe the producer's status. It cannot read messages,
transfer files, pin commits or verify that the work changed. A caller can
also request a review through the CLI. Check the actual revision before
confirming either send.

## Adapt the guest

The [source](loop.c) stores a two-digit version, two status digits and one
digit per round. Event 7 supplies the reviewer and producer statuses in
that order. Only action 1 can propose a send. Event 3 with value 1 records
submission. The guest keeps waiting even if the reviewer goes idle. Only
event 8 provides a verdict. Its value is an integer from 1 through 65535
with no extra bytes. The guest defines the meanings of 1 and 2. Zerus
checks the request and its origin before delivering the code.

A receipt or reply clears both statuses until the next snapshot. A reply
can arrive while either status is still unknown. **Refused**, **Unknown**
and **Unsupported reply** end the loop without approval. Inspect the
session after an unknown outcome and never resend on timeout.
