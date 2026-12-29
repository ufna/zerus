# One trust decision for an extension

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

Run from the root of a trusted source checkout with Python 3.9 or later.

```sh
python3 -B scripts/extensions/provider_lab/trial.py --trace
python3 -B -m unittest discover -s scripts/extensions/provider_lab
```

[The driver](../scripts/extensions/provider_lab/trial.py) creates a temporary
directory, uses only the bundled fixtures and prints JSON. It never invokes
an agent or connects to a computer. The two providers are ordinary trusted
Python in this test process. Do not substitute untrusted code. A function
boundary offers no isolation from the operating system.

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
own major and minimum minor. The following experimental shapes are all
version 1.0. No Zerus application version appears in the negotiation.

| Request fields | Response |
| --- | --- |
| `op=targets` | Ordered opaque handles for the approved computer and account pairs. |
| `op=start`, `id`, `target` | Confirmed with a new session handle, refused or unknown. |
| `op=send`, `id`, `session`, `text` | Delivery status only. The session remains occupied until explicit settlement. |
| `op=receipt`, `id` | Absent, unknown or confirmed. A confirmed send may also carry a result or cancellation. A disabled installation is refused. |
| `op=interrupt`, `id`, `session`, `expected` | Interrupt only the named active request. A late interrupt cannot affect its replacement. |
| `op=events`, `after` | Up to five events and a cursor, or an explicit gap outside the latest 16 events. |
| `op=snapshot` | Current cursor and bounded settled session bindings, including active request IDs. After a gap, also recover each outstanding receipt independently. |

Example requests for a channel already bound by the driver

```python
target = call({"op": "targets"})["targets"][0]
request = {"op": "start", "id": "start-1", "target": target}
status = call({"op": "receipt", "id": request["id"]})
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

## What remains open

This model uses one SQLite authority. Both simulated owners share a counter,
so a disconnected owner cannot independently spend the same budget.
Revocation blocks new admissions immediately and stays pending until every
owner can acknowledge. There is no distributed protocol, live caller proof,
installation or update path, UI, native permission broker or sandbox here.
The interruption tests inject exceptions and reopen a database. They do
not establish power-loss safety. Event pages are bounded. The request
journal lasts only for the disposable trial.

Before adopting this in a live product, test authenticated channels, real
process failures and partitions, upgrade with pending effects, migration,
rollback and the [independent provider test](extension-provider-qualification.md#independent-provider-test).
