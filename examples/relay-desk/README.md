# Relay desk

Relay desk coordinates a producer and a reviewer in two local Codex
sessions. You check the producer's work before handing it over. Zerus
asks you to confirm a message to the reviewer. You record the final
decision after reading the review. The guest sees both sessions' status
and the delivery receipt. It cannot read either conversation or send
anything to the producer.

## Build and test offline

From the repository root, choose a new output file. Use Clang with a
wasm32 backend, wasm-ld and Node.

```sh
sh examples/relay-desk/build.sh "$PWD/relay.wasm"
node examples/relay-desk/test.mjs "$PWD/relay.wasm"
```

The test uses fresh Wasm instances with synthetic observations, actions
and receipts. It needs no Zerus installation or account.

## Try it on Linux

Use the [resident preview](../../docs/resident-services.md) with the
background service running. Check `hgs extension resident --describe`
for `supported: true` and `session.observe.set/1`. Set `PRODUCER` and
`REVIEWER` to two distinct expendable local Codex sessions with established
conversations. The reviewer needs a checkout containing the producer's
commit. Arrange that separately.

```sh
session_target() {
  hgs inspect "$1" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
    {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}'
}
reviewer=$(session_target "$REVIEWER")
producer=$(session_target "$PRODUCER")
jq -n --argjson target "$reviewer" --argjson producer "$producer" \
  --arg module "$PWD/relay.wasm" --arg sha256 "$(sha256sum relay.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"example.relay-desk",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":true,
            "session.observe.set/1":[$producer]}}' |
  hgs extension resident
```

Open **Services → Relay desk**. Both the page and the tab display the
latest sampled statuses. Use the page for the following decisions.

1. Inspect the producer's work. When both sessions are idle, choose
   **Accept handoff** to record your acceptance of that work. This also
   prepares one message for the reviewer.
2. Verify the reviewer's latest commit still matches the work you
   inspected. The guest has no access to Git and cannot pin a commit.
   Check the recipient and text in **Review and send…** before confirming.
3. **Submitted** records delivery to the terminal. Open the reviewer's
   conversation to read the result. When both sessions are idle, choose
   **Pass review** or **Request changes**. Either choice ends this run
   and records a local decision. Neither sends another message.

The exact proposed message is shown below.

> Review the handoff in the latest commit and report any required changes here.

If the first attempt shows **Refused**, the handoff stays accepted.
When both sessions are idle, check the work again and choose
**Accept handoff** for one final attempt. **Unknown** blocks new actions.
Inspect the session before taking further steps.

## Adapt the guest

The [source](relay.c) assigns the recipient to the reviewer and the
extra observation to the producer. Event 7 appends two status bytes in
that order after the private state. Each sample replaces the previous
pair, including after a cursor gap. Idleness alone never advances the
workflow. A receipt clears both observations until the next sample.

Six hex digits hold the format version, reviewer status, producer
status, the first and second delivery attempts and the decision.
Action 1 alone can propose a send. Actions 2 and 3 record the operator's
judgment. A caller can invoke these actions through the CLI as well.
An action records what the caller chose. It supplies no independent
proof that work happened or that a specific person approved it.
