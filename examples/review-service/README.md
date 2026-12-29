# Code review

This WebAssembly service asks Zerus to open a blank Codex session, then
offers one code review assignment after you switch observation to that
session. You choose whether to approve each step. The reviewer reports
in its own conversation. The service sees only status and receipts.

## Build and test offline

Use Clang with a wasm32 backend, wasm-ld and Node. From the repository
root, choose a new output file and run these commands.

```sh
sh examples/review-service/build.sh "$PWD/review.wasm"
node examples/review-service/test.mjs "$PWD/review.wasm"
```

The test uses fresh Wasm instances with synthetic observations and
receipts. It needs no Zerus installation or account.

## Try it on Linux

Use the [resident service preview](../../docs/resident-services.md) with
the background service running. Set `SESSION` to an expendable local Codex
session with an established conversation at the root of a trusted Git
repository with a commit. Check `hgs extension resident --describe` for
`supported: true` and the grants below before installing.

```sh
target=$(hgs inspect "$SESSION" | jq -ce 'select(.session_id and .run_id and .conversation_id) |
  {name, sessionId:.session_id, runId:.run_id, conversationId:.conversation_id}')
jq -n --argjson target "$target" --arg module "$PWD/review.wasm" \
  --arg sha256 "$(sha256sum review.wasm | cut -d' ' -f1)" \
  '{op:"install",id:"example.review",$module,$sha256,$target,
    grants:{"session.observe/1":true,"session.send.review/1":false,
            "session.start.review/1":true,"session.worktree.review/1":true,
            "session.follow.review/1":true,"session.follow.message.review/1":true}}' |
  hgs extension resident
```

Open **Services** and choose **Code review**.

1. When the selected session is idle, choose **Prepare session**, then
   **Review and start…**. Check the account, folder, branch and commit.
   The purpose stays in the launch review. Git can run hooks and
   filters. Revocation keeps the new working folder and branch.
2. Once the new session establishes a conversation, choose **Review and
   switch…**. Confirm that the new session is the one you want. The
   service stops observing the source. This switch is permanent.
3. When the reviewer is idle, choose **Prepare message**. Check the
   recipient and exact text in **Review and send…** before confirming.

> Review the latest commit for regressions and report your findings here.

The message asks about the latest commit in the reviewer's checkout.
Check the branch before sending if someone else may have updated it.
Omit `session.worktree.review/1` at installation only if you want both
sessions to share the source folder.

## Adapt the guest

The [source](review.c) keeps four hex digits for the format version,
current session role, latest status and proposal phase. Action 1 requests
the launch. Only the first event 5 after an accepted launch unlocks
action 2. That action proposes a `send` intent while the reviewer is idle.
Zerus binds the recipient and confirms the text separately. The source
session has no send grant.

The **Message** row shows **Accepted** when Zerus confirms submission.
Open the conversation to read the result. **Refused** ends the request.
For **Unknown**, check the session before taking further action. The
guest keeps observing the reviewer after all three outcomes and never
repeats a proposal, including after a restart.
