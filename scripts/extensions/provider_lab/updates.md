# Updating a trusted session provider

The trusted operator approves one replacement digest for an existing installation.
The replacement inherits its project, target slots, current sessions, deadline,
remaining budget and receipt history. It can read the module's private state.
Only approve a compatible successor that can interpret saved requests.
The worker and desktop display port have no update operation.

An owner can pin its grant to the reviewed program. If any authorization
receipt includes `pinned: true`, the operator refuses both upgrade and
rollback before staging a change or closing any grant. Finish the original
work and release the installation before approving a replacement.

For an active `Host`, use the reviewed program and its SHA-256 digest.

```python
from session_update import cancel, upgrade, resume, rollback

status = upgrade(host, candidate_path, approved_digest, schema=2)
```

An `"active"` result means the successor is ready. Register a new `SessionViews`
instance using the current host. Old views, callbacks and other open host
instances cannot act on the replacement. Read private data through
`host.state_dir` because its location changes with each activation.

A `"pending"` result means that old reservations must settle first. The
operator can schedule a bounded turn and check again later.

```python
if status == "pending":
    host.pump()
    status = resume(host)
```

During this interval guest steps, new reservations, notifications and views
are paused. The pump can still issue a previously reserved start or send once
under its original authority. An uncertain delivery allows only evidence
lookups. A submitted send waits for the owner's authenticated numeric result.
For a lost start response, use `host.recover_start(effect_id, known_name)`
with a verified name. Check `host.audit()` for outstanding requests. A missing
result can block the transition indefinitely. To keep the current release,
call `cancel(host)` before rotation starts. Cancellation returns `"active"`,
discards the candidate and preserves outstanding requests, current inboxes,
receipts, remaining budget and the previous rollback option. Continue the
original work with `host.pump()`. To stop the installation use
`host.revoke()`. Revocation does not stop agents or replay any requests.

## Recovery

After an interruption, reopen the same private directory with
`Host(root, cli=cli)` and call `resume(host)`. This can repeat ownership
checks and inbox enrollment with saved keys. It never sends input or launches
a session. Check `host.active(host.generation)["digest"]` against the approved
digest when the result is `"active"`. The previous release can still be active
if the process exited before saving the transition.

Once all reservations settle, the operator verifies the staged files, program
digest and deadline before entering `updating`. A damaged copy detected here
leaves the old generation active with the transition still pending. Call
`cancel(host)` to resume module execution and prepare a fresh copy.

Entering `updating` closes the cancellation window. The operator closes all
previous inboxes and repeats those checks before committing a new generation
and switching the private checkpoint. Damage discovered at this point blocks
the switch. Use `host.revoke()` if the exact staged copy cannot be restored.
A disconnected owner can leave the installation fenced in `updating` or
`enrolling`. Restore connectivity and use
`resume` or complete revocation. Each owner receives a fresh key for the new
generation and at most the remaining budget. A zero budget leaves all inboxes
closed and keeps existing receipts readable. Expiry and revocation block
activation. Unresolved display commands or notifications must settle before
an update can begin.

## State and rollback

Initial private state uses schema 1. Omitting `schema` on upgrade preserves
the current schema. Supply the target schema explicitly for any change.
A schema change requires the newer program to declare
`API = {"migrate": 1}` and implement `migrate(path, event)` in both directions.
The callback receives `{"from": old_schema, "to": target_schema}` and returns
exactly `{"schema": target_schema}` after writing the private copy.
It runs in the isolated Linux worker without a session operation port.
Preserve pending request bodies and IDs so the next step can query their
receipts. Keep the checkpoint within 128 entries and 16 MiB, including SQLite
sidecars. Links and special files are refused. A failed migration leaves the
previous release and its checkpoint intact.

For one rollback, review the previous digest and call
`status = rollback(host, approved_previous_digest)`. Follow the same pending
and recovery steps. The newer program converts the latest checkpoint back
to the earlier schema. Rollback creates another generation and preserves
work performed since upgrade. It cannot reset a budget or restore an old key.

This source SDK assumes trusted operator storage. Keep the whole directory
private. Interrupted copies and removal may leave inactive private data there.
The tests use two synthetic SQLite owners. They kill the operator with
`SIGKILL` before the first revoke, after each owner commits a revoke or a
grant but before the operator records the reply, and after the generation
commit before enrollment. They do not establish power-loss recovery or
protection from a compromised operator.
