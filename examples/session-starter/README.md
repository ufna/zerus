# Session Starter

This independent Wasm example requests one blank Codex session in the
selected session's folder, using its account. Zerus chooses the launch
details and asks for confirmation in the desktop app. The purpose appears
in the review. The new session receives no initial prompt.

## Build and check

Use Clang with a wasm32 backend, wasm-ld and Node. From the repository root,
choose a new path for the output and run these commands.

```sh
sh examples/session-starter/build.sh "$PWD/starter.wasm"
node examples/session-starter/test.mjs "$PWD/starter.wasm"
```

The Node check instantiates a fresh module for each event. It can run without
Zerus or a Codex account. The module has no imports or dependencies on Zerus
source code.

## Try it in Zerus

Use the Linux [resident service preview](../../docs/resident-services.md)
with a disposable local Codex session and a running background service.
Set `SESSION` to the exact name of the selected session.

```sh
target=$(hgs inspect "$SESSION" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
  {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}')
jq -n --argjson target "$target" --arg module "$PWD/starter.wasm" \
  --arg sha256 "$(sha256sum starter.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"example.starter",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":false,
            "session.start.review/1":true}}' |
  hgs extension resident
```

Open **Services** and choose **Session starter**. While the selected session
is idle, press **Prepare session**. Review the folder and account carefully.
Both sessions will share that folder. Decline to leave the workspace unchanged.

## How it works

The guest stores two hex digits for the last observed status and the request
phase. Only action 1 while idle emits the following intent.

```json
{"kind":"start","text":"Open a blank Codex session for a second opinion."}
```

The host generates a token, a session tag and a directory identity for
review. These values stay outside the guest. The module sets no timer and
never repeats a request automatically. Receipt 1 means accepted, 2 refused,
3 unknown. A refusal permits another button press after a fresh idle
observation. Acceptance and uncertainty both end this installation's workflow.

The [integration tests](../../tests/test_resident_service.py) use a private
tmux socket and scripted Codex. The optional confirmed-start test uses a
Rust test binary to supply consent and checks the resulting session. The
ordinary CLI test checks that it cannot approve the launch.
