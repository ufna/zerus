# Relay process example

An independent author received the [trial interface](../../docs/provider-sdk.md)
and a workload brief. The author supplied [Relay](relay.py) and
[standalone tests](test_relay.py) without the host implementation.
Relay owns jobs, dependency edits, assignment, review codes, its build
barrier and SQLite. [Tide](../../scripts/extensions/provider_lab/tide.py)
owns two probes, JSON and a different action named `next`.

## Worker instructions and results

Both modules expose `native_step(path, call)` for the
[session contract](../../docs/provider-sdk.md). The module writes the exact
instruction into its checkpoint before dispatch. The host supplies the
return route and delivers the worker's unsigned integer unchanged. Unknown
delivery or a confirmed send with no answer keeps the original request
pending. If its receipt disappears after dispatch was reserved, the module
stops for investigation. Use separate checkpoints for the simulator's
`step` and the session contract.

Relay asks the lead to count the integers from 1 through 30. Two workers
alternate computing squares. The reviewer sees each worker's actual answer
and returns 1 for a match or 2 for a correction. For job 20 Relay deliberately
asks for one extra unit on the first pass. The reviewer should flag 401
with code 2 and accept 400 with code 1 on the next pass. After job 15 the lead
checks the sum of all 30 squares. That arithmetic exercise stands in for
a build. Relay checks every answer, including the review decisions, and
keeps the original integers in SQLite. A complete run without interruptions
uses four starts and 64 sends.

Tide checks two synthetic gauge readings. It asks for `173 + 98` and
`90 - 90`, saves the answers in JSON and counts correct readings as healthy.
Neither probe asks a worker to inspect the computer.

## Reproduce from a trusted checkout

Run from the repository root with Python 3.9 or newer. Isolation uses
Bubblewrap on Arch Linux. On another POSIX machine, pass
`--trusted-portable` to qualify.py or gateway.py **only for code you
trust with your full user privileges**. The Linux restrictions also
remain experimental. Do not run downloaded packages with these tools.

```sh
python3 -B -m unittest discover -s examples/relay
python3 -B -m unittest discover -s scripts/extensions/provider_lab
python3 -B examples/relay/qualify.py
python3 -B examples/relay/qualify.py --worktree
python3 -B scripts/extensions/provider_lab/owner.py
python3 -B scripts/extensions/provider_lab/peer_trial.py
```

[The workload driver](qualify.py) uses a temporary directory, freezes
the common host modules and checks them again after removing Relay.
It edits job 4, pages the graph, switches selections, returns a review,
exits one simulated worker, rejects its late result and verifies the
fixed test runner's Python bytecode. The runner takes no commands from
the provider. A pending request spans a schema upgrade, restart and
rollback using the same example file. The lifecycle tests separately
exercise two different immutable releases. Expect 30 jobs, 70 markers
including five starts, a rejected late operation and Tide still available.

With `--worktree`, the trusted runner creates its own temporary Git
repository and a detached checkout pinned to a synthetic base. It checks
the fixed program's output and records the request, source and artifact
hashes. It verifies the candidate's parent, checks the committed bytes,
then asks Git to verify the base and create a fresh result ref in one
transaction. After a lost reply only a read of that ref is appropriate.
The checkout, result ref and single-use attempt disappear with the fixture.

This runner has the operator's OS permissions. It receives no command,
path, ref name or repository from the guest. The experiment exercises
conditional publication inside a module. It cannot grant an independent
provider a lease on a user's project or merge into the user's branch.

For a second physical marker owner, add `--ssh ALIAS` to qualify.py
and peer_trial.py using a trusted, already configured SSH alias with
`/usr/bin/python3`. This explicitly runs the reviewed owner kit on
the peer in a temporary directory. Only a synthetic identifier and
payload digest cross the data connection. The second test interrupts
its own SSH data process and checks both durable journals after
reconnection. It never interrupts an agent or disables the network.

## Inspect the UI

Use a private throwaway directory and the hashes of both local files
after reviewing them. Run the following in a POSIX shell and keep it open.

```sh
preview=$(mktemp -d)
kit=scripts/extensions/provider_lab
python3 -B "$kit/gateway.py" --socket "$preview/display" \
  --provider demo.relay examples/relay/relay.py RELAY_SHA256 \
  --provider sea.tide "$kit/tide.py" TIDE_SHA256
```

Start a separate development desktop with `ZERUS_PROVIDER_V1_SOCKET`
set to that absolute socket path in its launch environment. The desktop
checks once at startup. Existing windows keep their environment.
With no configured socket the entry is hidden. Open **Local providers**
in the rail or in a running session. Try `04 01` in the dependency field,
advance a page, then switch to Tide and choose the other probe. The tab
selection is a transient UI identifier. It gives no access to the actual
session. The bridge exposes only the renderer and edits. The workload
driver runs the scheduler in a separate disposable environment.

Stop the gateway with Ctrl+C. Its reserved directory
`.zerus-provider-v1` stores the trusted programs, checkpoints and receipts.
A relaunch using the same directory and pins retains edits. After an
interrupted startup, use a fresh socket name if the old endpoint cannot
be identified. Keep that folder private. Remove only your own throwaway
directory after both the gateway and test desktop have exited.

## What this tests

The host validates plain text, graph bounds and offered actions. It
binds a one-use ticket to the exact activation, view, selection and
surface. The provider rechecks its revision under its own transaction.
After a lost response the host only checks the original outcome.
An unresolved command blocks fresh actions and version changes. Display
offers expire after ten minutes. The gateway retains up to 64 open
offers and 256 settled receipts in addition to unresolved commands.

The offline workload and display trials above use no live agents. See the
[qualification criteria](../../docs/extension-provider-qualification.md)
for the remaining admission, worker identity and product tests.
