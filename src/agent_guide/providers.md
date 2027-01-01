Session and process providers (hgs guide providers)

Local tabs and pages (see examples/extensions/focus-queue.py).
Keep the first JSON line with your id and name. Implement view,
command and outcome in one Python file. provider.view/1 grants no
session control. Install in Settings > Extensions > Local providers.
Only the person may approve in the native dialog. Never fake consent.

Sessions (examples/workroom/workroom.py or examples/whitewh/whitewh.py).
Use provider.session/1 with targets "1" to "16" in order. Enable defaults to
local Codex. In Choose agents and computers, the person picks Codex or Claude,
host and optional account per session. Kimi requires an existing Kimi Code
session with a conversation and kimi in sessionAuthority.existingAgents.
One approval allows up to 128 starts and sends combined across hosts in 24h.
OS permissions apply. Share files separately. Keep the desktop running.
Disable leaves sessions open. Reconnect offline hosts to finish disabling.
See docs/provider-sdk.md.

A trusted Linux operator can approve one exact program and selected or
fresh launch slots once (docs/provider-sessions.md).
With sessionAuthority.existingSession on the owner, a selected slot
attaches only the reviewed live conversation with its history and
permissions. No fallback launch. Modules and messages cannot pick sessions.
native_step uses targets, start, send and receipt. The result inbox grants
no control. On each executing host check
sessionAuthority.api for session.owner/1 in hgs extension provider
--describe. Never fall back to direct launches or sends. A person can
list local approvals and suspend grants with the operator offline.
echo '{}' | hgs extension provider access --json
With sessionAuthority.firstMessage the operator sends a fresh Codex its
first job. Wait for a verified result before using the conversation.
Never send a separate greeting or auto-answer native prompts.
Keep workflow rules in the module. For stateful modules and reversible migration
see examples/foundry/README.md.

Linux/macOS process providers need no waiting session. Check
hgs extension provider --describe per owner. On the original worker
submit one integer via hgs extension provider result --json
using only its assigned ticket. Keep operator keys private. On reply loss,
the operator reads receipt. Never repeat work to recover results.
See docs/provider-results.md.
