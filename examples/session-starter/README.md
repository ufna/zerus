# Session Starter

This independent Wasm example requests one blank Codex session in the
selected session's folder, using its account. Zerus chooses the launch
details and asks for confirmation in the desktop app. The purpose appears
in the review. The new session receives no initial prompt. A separate,
optional confirmation moves status observation to that new session.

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

## Give the reviewer a separate checkout

Start the source session at a Git repository root with a commit. To leave
uncommitted edits with the author, include `"session.worktree.review/1":true`
in the installation grants alongside `"session.start.review/1":true`.
Use the same Wasm file. Check `hgs extension resident --describe` for
`worktree.grant` before installing. Verify the commit and new branch in
**Local services** and confirm **Create worktree and start**. Git can run
hooks and filters. A failed launch can leave files and a branch. Review
the [worktree requirements and recovery rules](../../docs/resident-services.md#start-in-a-separate-worktree)
before trying it. Revocation keeps the checkout.

## Follow the new session

The install command above keeps observation on the original session. To
try the one-way switch, use the following grants when installing the module.
Keep the start grant enabled. Zerus refuses the follow grant on its own.

```json
{
  "session.observe/1": true,
  "session.send.review/1": false,
  "session.start.review/1": true,
  "session.follow.review/1": true
}
```

After confirming the launch, wait for the new session to establish its
conversation. Zerus keeps observing the original session until you confirm
the switch in the desktop app. The page and tab then show **Following**
and the created session's **Idle**, **Busy** or **Offline** status.
Observation is read-only. This installation cannot switch back, send a
message or start another session. Revoke the service to end observation.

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
observation. Acceptance and uncertainty both end the launch workflow.

With the follow grant, an accepted launch can expose `follow.state` as
`waiting` until the host verifies the exact created session, run and
conversation. At `ready`, the native review can use `follow.target`.
After confirmation, `entry.target` becomes that target and `follow.state`
becomes `active`. Identities stay in Zerus. The guest now receives event 5
instead of event 1 for every observation, including after a restart. Both
events use values 1 for idle, 2 for busy and 3 for offline. A different run
under the same name is offline for this installation.

The [integration tests](../../tests/test_resident_service.py) use a private
tmux socket and scripted Codex. The optional tests use a Rust test binary
to supply the two confirmations separately. They also verify that an
ordinary CLI process cannot confirm either operation.
