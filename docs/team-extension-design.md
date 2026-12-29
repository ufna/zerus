# Extending Agent Teams

A package can own an independent task board and review route. The
[retired package planner](extension-team-engine.md) retains read-only
history. The built-in `workspace.agent-teams` owns
the native service selected at compile time. Installing a team workspace
does not transfer that service's authority or change an existing session.

## Installed boundaries

| Consumer | Implementation | Authority |
|---|---|---|
| Workspace | [Agent Teams](../client/src/extensions/agentTeams.tsx) registers four pages, rail entries, settings, width, the session tab, creation and lifecycle | Reads the existing computer preview. Layout changes and window diagnostics leave the service alone. |
| Task surfaces | [Access](../client/src/extensions/agentTeamAccess.ts) and [contributions](../client/src/extensions/agentTeamTasks.ts) resolve membership, routing and actions | Host checks machine, session and task bindings. An old open page does not grant access. |
| CLI and background service | [TeamsServiceV1](../src/desktop/team_extension.rs) selects dispatch, write classification, custody and a worker together | Host enforces caller and transport rules, accepts fleet events, and waits for physical drain before replacement. |
| Author tools | [Plans and decisions](extension-workflows.md) expose independent `teams.plan/1` and `teams.proposal/1` previews | The caller supplies reference evidence. Review and execution are separate native operations. |
| Independent tasks | [Package boards](extension-boards.md) add a host page and a session tab, with attempts, history, receipts and ordered events | Local labels and conversation links confer no member authority. No native Tasks writes. |
| Historical transfers | [Read receipts and export](extension-team-engine.md) | The desktop can check the original of an unknown transfer. The retired bridge cannot send or refresh work. |
| Computation | [Local metric](executable-extensions.md) with an explicit input grant | One calculation on two counts. No task, session, event, tool or network handle reaches the guest. |

The workspace API and the service interface evolve separately. A version
constraint belongs to the interface the contribution consumes. Keep the
existing preview setting, CLI, persisted teams and links stable across
desktop upgrades. Only the built-in provider implements the service today.

## Why a second engine needs its own records

In [Zerus Teams](agent-teams.md) the board links nodes to ordinary project
Tasks and their UUIDs. A validation stage can have its own assignment.
In the reviewed [WhiteWh revision](https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a),
the [task and attempt model](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/model.rs#L2438-L2592)
and [pipeline](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/pipeline.rs#L396-L445)
belong to a separate engine with its own persistence, worker and stage
runs. Sharing graph concepts does not make the records interchangeable.
The [designer](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/client/src/ui/teams/TeamDesigner.tsx#L26-L64),
build brokers, participant tabs and per-session workflow also require
entry points outside a team page.

A provider should own its tasks, dependencies, attempt history and
transition rules. A host link can point to an existing project Task when
someone explicitly attaches one. A task may have no such link. For
example, returning a stage to an author may create a new attempt in one
provider and a fresh project assignment in another. Showing the prior
report must never authorize a decision on its replacement.

## Test provider replacement

The [independent provider test](extension-provider-qualification.md)
maps the fork's needs to host operations and provider decisions. An
ordinary board routing comparison cannot establish replaceability.

The old package scheduler varied routing, staffing and four fixed views.
It could not own a different task model or replace native worker custody.
Keep scheduling policy with the provider. The [host design](extension-host-design.md)
defines the remaining release tests, including restart, disconnection,
cancellation and concurrent providers. The narrower comparison below
continues to exercise ordinary boards.

### Run the routing comparison

The [same fixture](../examples/extensions/teams-benchmark.json) drives
the shipping Teams docs pipeline and an installed package with independent
task IDs. Both use a two-round limit for this test. The native default is
three. Compare the destination and round after verification.

```sh
cargo test --locked --manifest-path crates/team-plan/Cargo.toml --test extension_benchmark
cargo test --locked --manifest-path client/src-tauri/Cargo.toml --lib settings::extension_packages::board::tests::workflow
```

To reproduce the public author and user path on Linux or macOS with a
matching CLI and desktop binary, run the following from the repository root.
Use absolute paths to the actual binaries. On macOS use the executable
inside the application bundle.

```sh
python3 -B scripts/extensions/teams_benchmark.py --hgs "$HOME/.local/bin/hgs" --desktop "$HOME/.local/bin/hgs-tray"
```

The script uses temporary homes, CLI calls and the actual desktop store.
It prints synthetic per-action traces without credentials. A second package
keeps the same task and stage IDs and repeats verification on a return.
The first package sends work back to implementation. Neither package
requires native team membership, agents or a publication account.

This first test uses ordinary board rows, without a team engine.
Native Teams creates a separate verification assignment and can accept a
passing result automatically. The package uses explicit host review of each
stage. Escalation leaves it awaiting reassignment on its own board. No
native inbox item is sent. The gate measures routing only. The pure native
rule can defer mismatched evidence to the lead, while the operations layer
rejects stale decisions before applying that rule.
