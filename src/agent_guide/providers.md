Session and process providers (hgs guide providers)

For a local tool with a page and a session tab, start with
examples/extensions/focus-queue.py and docs/provider-sdk.md. Keep its
first-line JSON header, choose your own id and name, and implement view,
command and outcome in one Python file. Use provider.view/1. This grants
no session control. Install in Settings > Extensions > Local providers.
The person approves execution in a native dialog. Never simulate consent.

To use ordinary sessions from a local file, start with
examples/workroom/workroom.py or examples/whitewh/whitewh.py.
Use provider.session/1 and a targets string
from "1" to "4". Targets are ordered. Enable starts with local Codex.
In Choose agents and computers the person can select Codex or Claude,
a computer and an optional account for each session. One approval covers
up to 128 starts and sends over 24 hours across all computers. Agents have
their normal OS access. Arrange shared files separately. Keep the desktop
running. Disable leaves sessions open. If a computer is offline, reconnect
and finish disabling. See docs/provider-sdk.md for recovery.

The source SDK offers the same session/1 operations in
docs/provider-sessions.md. A trusted Linux operator can approve an exact
program and selected or fresh launch slots once. With
sessionAuthority.existingSession on the owner, a selected slot attaches
only the reviewed live conversation. It cannot fall back to a new launch.
The session retains its history and normal permissions. Neither the module
nor its messages can select a session. The native_step entry point uses
targets, start, send and receipt. The result inbox alone grants no control.
Check sessionAuthority.api for session.owner/1 in hgs extension provider
--describe on every executing computer. Never fall back to direct launches
or sends. A person can list local approvals with
echo '{}' | hgs extension provider access --json
and suspend an exact grant there, even when the operator is offline.
With sessionAuthority.firstMessage, let the operator send the first job
to a fresh Codex. Wait for the verified result before using its conversation.
Never send a separate greeting or answer a native prompt automatically.
For a stateful example with a page, tab, commands, operator input and
reversible migration, follow examples/foundry/README.md. Keep workflow
rules in the module. Check docs/provider-sdk.md for callback contracts.

Process providers on Linux and macOS can collect worker results without
a waiting session. Check hgs extension provider --describe on each owner.
Use only a ticket assigned to this original worker. Submit one integer
with hgs extension provider result --json on the worker computer. Keep
operator keys private. The operator reads receipt after a lost reply.
Never repeat work to recover a missing result. See docs/provider-results.md.
