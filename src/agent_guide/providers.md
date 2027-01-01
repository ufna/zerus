Session and process providers (hgs guide providers)

For a local page and tab see examples/extensions/focus-queue.py and
docs/provider-sdk.md. Keep the JSON first line with your own id and name.
Implement view, command and outcome in one Python file. provider.view/1
grants no session control. Install in Settings > Extensions > Local
providers. Only the person may approve in the native dialog. Never fake
consent.

For ordinary sessions see examples/workroom/workroom.py or
examples/whitewh/whitewh.py. Use provider.session/1 with targets "1" to
"16" in order. Enable defaults to local Codex. In Choose agents and
computers the person selects Codex or Claude, computer and optional
account per new session. Kimi requires an existing Kimi Code session
with an established conversation and kimi in sessionAuthority.existingAgents.
One approval covers up to 128 starts and sends total
across computers in 24 hours. Normal OS permissions apply. Share files
separately. Keep the desktop running. Disable leaves sessions open.
Reconnect offline computers to finish disabling. See docs/provider-sdk.md.

With the SDK in docs/provider-sessions.md a trusted Linux operator can
approve one exact program and selected or fresh launch slots once.
With sessionAuthority.existingSession on the owner, a selected slot
attaches only the reviewed live conversation with its history and
permissions. No fallback launch. Neither module nor messages pick a
session. native_step uses targets, start, send and receipt. The result
inbox grants no control. On every executing computer check
sessionAuthority.api for session.owner/1 in hgs extension provider
--describe. Never fall back to direct launches or sends. A person can
list local approvals and suspend a grant even if the operator is offline.
echo '{}' | hgs extension provider access --json
With sessionAuthority.firstMessage the operator sends a fresh Codex its
first job. Wait for the verified result before using the conversation.
Never send a separate greeting or auto-answer native prompts.
See examples/foundry/README.md for stateful modules and reversible
migration. Keep workflow rules in the module.

Linux and macOS process providers need no waiting session. Check
hgs extension provider --describe per owner. On the original worker
computer submit one integer with hgs extension provider result --json
using only its assigned ticket. Keep operator keys private. On a lost
reply the operator reads receipt. Never repeat work to recover results.
See docs/provider-results.md.
