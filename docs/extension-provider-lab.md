# One trust decision for an extension

This page describes the simulation. The [session/1 operator](provider-sessions.md)
can use ordinary managed sessions with a separately approved installation.

The target interaction is **Trust and enable**. Show who published the
extension, what it can do, which project, accounts and computers it can
affect, and when its permission ends. Use a short description and sensible
limits. Put the exact scope and budgets under details. Do not ask the
person to confirm each start, message or result inside the agreed scope.
Trust lasts until disabled by default. A deadline is optional. Reaching an
hourly limit stops new work without revoking the decision.

The extension makes its own decisions within that scope. A denied operation
stays denied. It cannot open an approval prompt or widen the scope by
retrying. The person can review a change from the manager or disable the
extension. Show outstanding work separately. Acknowledging a revocation
means the owners have stopped admitting new requests. A previously admitted
action may finish later.

This is an **offline design trial**. Installed [resident services](resident-services.md)
still require native review for each effect. The trial neither grants live
access nor loads installed packages.

## Reproduce the trial

Run from the root of a trusted source checkout on Linux or macOS with
Python 3.9 or later.

```sh
python3 -B scripts/extensions/provider_lab/trial.py --trace
python3 -B -m unittest discover -s scripts/extensions/provider_lab
```

[The driver](../scripts/extensions/provider_lab/trial.py) creates a temporary
directory, uses only the bundled fixtures and prints JSON. It never invokes
an agent or connects to a computer. It prints the source hashes of the shared trial modules. Each provider now runs in its own child process.
The portable run still gives trusted fixture code the user's OS rights.
Never use these commands to run untrusted code.

| Fixture | Independent state | Expected outcome |
| --- | --- | --- |
| [Cedar](../scripts/extensions/provider_lab/cedar.py) | SQLite checkpoint, batch, attempt and review phase | A lead, two alternating implementers and a reviewer finish 30 dependent batches with one return. Four starts and 92 messages. |
| [Tide](../scripts/extensions/provider_lab/tide.py) | JSON file, outstanding probe and health reports | Two starts and two probes obtain two explicit health results. |

Both fixtures use request ID `start-1`. Their handles and receipts must
remain independent. The driver accepts two scopes, one per installation.
It simulates a lost acknowledgement after a confirmed send, reopens the
host database and checks that the provider resumes through its original
receipt. Expect 100 unique effects and two trust decisions. The driver
supplies synthetic result codes. It does not import data, test the health
of a real machine or measure model quality.

## Process boundary

The parent selects an active generation, checks the exact fixture bytes
against the approved digest, stages those bytes and starts the child with
a private socket and an empty environment. It derives the state directory
from the installation generation, or uses the operator's private activation
directory for a staged lifecycle. A fresh installation gets fresh state.
The child knows no routing secret. The parent chooses the channel's
principal and rechecks the grant at the start of each step and on each call.
Only the parent controls the simulated clock, decisions, faults and results.

The [channel](../scripts/extensions/provider_lab/channel.py) permits one
step at a time. Each step has a fresh correlation token, up to four calls
and at most one effect. Frames are length-prefixed UTF-8 JSON objects up to
4 KiB. A separate display or migration reply can use up to 64 KiB.
These methods have no effect port. Invalid frames, a lost connection or a provider I/O deadline of five
seconds close that worker. The deadline does not preempt synchronous
host database work. The original request stays authoritative on restart.

For an additional mount and namespace trial on Arch Linux with system
Python and Bubblewrap, run

```sh
python3 -B scripts/extensions/provider_lab/trial.py --isolate --trace
ZERUS_LAB_BWRAP=1 python3 -B -m unittest discover -s scripts/extensions/provider_lab
```

This mode requires the Arch loader layout, user namespaces and the
requested Bubblewrap options. There is no automatic fallback. It mounts
the runtime and staged files read-only, gives each child its own writable
state directory and uses a separate network namespace. The check for a
hidden host marker and a writable private checkpoint runs only in this
mode. Neither mode qualifies third-party code for installation.

## Try a different scheduler

Implement `step(path, call)` with a private file per installation, using
only JSON values over `call`. The driver serializes steps per file. Save
the request and its ID before calling out. Do bounded work, return a
summary and reopen the same state on the next step. A lost response must
not trigger a second send. Check the original receipt. An unknown outcome
blocks that dependent step until there is evidence. A cancellation is
terminal for that request.

[The model](../scripts/extensions/provider_lab/lab.py) selects the installation
before calling a provider. The caller cannot select its principal in a
message. A decision creates a fresh generation pinned to a qualified package,
digest, project, operation set, targets, session and rolling hourly limits,
and optional expiry on a synthetic clock. Negotiate each requested operation by its
own major and minimum minor. The experimental receipt operation requires
version 2.0. The remaining operations use 1.0. No Zerus application version
appears in the negotiation.

| Request fields | Response |
| --- | --- |
| `op=targets` | Ordered opaque handles for the approved computer and account pairs. |
| `op=start`, `id`, `target` | Confirmed with a new session handle, refused or unknown. |
| `op=send`, `id`, `session`, `text` | Delivery status only. The session remains occupied until explicit settlement. |
| `op=receipt`, `request` | Provide the exact saved effect. A bare ID is invalid. Changed input under the same ID conflicts. Otherwise get absent, unknown or confirmed, with any result or cancellation. |
| `op=interrupt`, `id`, `session`, `expected` | Interrupt only the named active request. A late interrupt cannot affect its replacement. |
| `op=events`, `after` | Up to five events and a cursor, or an explicit gap outside the latest 16 events. |
| `op=snapshot` | Current cursor and bounded settled session bindings, including active request IDs. After a gap, also recover each outstanding receipt independently. |

Example requests for a channel already bound by the driver

```python
target = call({"op": "targets"})["targets"][0]
request = {"op": "start", "id": "start-1", "target": target}
status = call({"op": "receipt", "request": request})
if status["status"] == "absent":
    status = call(request)
```

IDs use 1 to 64 lowercase ASCII letters, digits, periods or hyphens.
Messages contain 1 to 256 UTF-8 bytes. Results are fixture-supplied integers
from 1 through 255. Their meaning belongs to each provider. Never infer
completion from idle status, delivery, a timer or an empty event page.

The sample providers request only the first four operations. Separate
[tests](../scripts/extensions/provider_lab/test_lab.py) cover interruption,
exit, event gaps, expiry, an unreachable owner during revocation, stale
handles, quota exhaustion and interruptions before and after the simulated
effect. Admission commits the reservation first. A lost receipt leaves the
request unknown and keeps the session unavailable for further effects.
Reusing an ID with different input is a conflict. The same effect request
cannot retrieve a result without receipt permission.

The operator can page unresolved requests and reconcile an exact request
against evidence committed alongside the simulated effect. Abandoning a
request permanently retires the handle and keeps its outcome unknown.
A trusted source can post ordered turn and attention observations in
events and snapshots 1.1. Attention grants no right to answer a prompt.

## Exercise process-owned views and migration

The [author kit](provider-sdk.md) defines the trial interface. The
[Relay exercise](../examples/relay/README.md) runs separate products on
one host, including a paged graph, revision checks, an update with an
outstanding result, a reverse migration and a restart. The operator owns
the scopes. The newer release implements both directions of a migration.
An activation change invalidates all earlier action tickets. An unresolved
command fences further admissions and version changes. Only outcome lookup
can settle that command. Disabling an installation fences new effects
before waiting for the worker. Checkpoint copies are bounded and serialized
against writers. Portable mode leaves a worker able to finish private
writes if its supervisor dies.

## What remains open

The model has a single SQLite budget authority. The optional SSH marker
trial uses separate owner journals and physical processes. Neither path
has a production native permission broker, agent authentication or
independent budget delegation across a network partition. Clock, result
ingress and launch identities are supplied by the harness. Power loss,
full OS confinement, source distribution and replacing the built-in
service remain open in the
[independent provider test](extension-provider-qualification.md#independent-provider-test).
