# Turn control

This WebAssembly service offers to interrupt the current Codex turn. It
needs no permission to send messages, create sessions or read transcripts.
Use it to try the [local Linux preview](../../docs/resident-services.md#interrupt-a-working-turn).

## Build and test offline

From the repository root, use Clang with a wasm32 backend, wasm-ld and
Node. Choose a new output file.

```sh
sh examples/turn-control/build.sh "$PWD/turn.wasm"
node examples/turn-control/test.mjs "$PWD/turn.wasm"
```

The test creates fresh instances and supplies synthetic status and
receipt events. It needs no account or Zerus installation.

## Try it on Linux

Use an expendable local Codex session with an established conversation.
Set `SESSION` to its name. Check that the background service is running
and `hgs extension resident --describe` reports `supported: true` and
`interrupt.grant` set to `session.interrupt.review/1`.

```sh
target=$(hgs inspect "$SESSION" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
  {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}')
jq -n --argjson target "$target" --arg module "$PWD/turn.wasm" \
  --arg sha256 "$(sha256sum turn.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"example.turn",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":false,
            "session.interrupt.review/1":true}}' |
  hgs extension resident
```

1. Open **Services → Turn control**. During a working turn choose
   **Prepare interruption**. Background jobs alone cannot enable it.
2. Check the recipient, start time and reason. **Decline** uses this
   turn's opportunity. **Review and interrupt…** opens a native dialog.
   Closing it leaves the proposal pending while the turn stays eligible.
3. If you confirm, check the session. **Submitted** means Zerus sent
   Escape. The agent may still be busy. Background jobs can continue.
   An **Unknown** result disables further proposals from this installation.

## Adapt the guest

The [source](turn.c) stores four hex digits for the format version,
eligibility, session status and last proposal phase. Event 6 advertises
an opportunity. Only action 1 returns the intent. The reason is for the
reviewer and never reaches the terminal. The guest has no turn identifier,
process handle or way to supply keys. A receipt clears eligibility until
the host supplies another observation.
