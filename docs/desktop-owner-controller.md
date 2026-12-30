# Owner-requested desktop settings on a Unix peer

A local agent can apply one reviewed setting on another configured Linux
or macOS computer during the person's direct [request](person-requests.md).
The destination must explicitly trust the controller for that operation.
Both computers need the bundled CLI and an initialized Zerus catalog. The
destination needs a working desktop service for the selected profile.
The usual service checks, including permission, revision and resource
checks, still apply.

## Provision one controller

Verify the SSH host, destination account and both Zerus machine UUIDs
independently. Use an existing trusted deployment channel. On the controlling
computer, set `machine` to the destination UUID and run locally

```sh
hgs desktop owner-action controller --machine "$machine" --json
```

This creates a private signing key in `owner-actions-v1` under the local Zerus
configuration directory, or reuses the existing key. Never copy or publish
`signing-key`. The output contains only the public key, source and destination
UUIDs, and an empty `operations` array. The empty list grants nothing.

In the public JSON, set `operations` to the exact settings the owner selected,
for example `["question_routes"]`. Install that JSON as UTF-8 in
`owner-actions-v1/controller.json` under the **destination user's** Zerus
configuration directory. Use a user-owned private directory (0700) and a
regular private file (0600) with a single link. Preserve existing
reservations. Use the same trusted channel to replace or remove the policy
to change or revoke future access. Review and apply cannot enroll a key.
The [Windows setup controller](desktop-windows-mode.md#owner-requested-setup-from-another-computer)
has a separate key, policy and protocol.

| Allowed policy entry | Effect eligible for review |
| --- | --- |
| `question_routes` | Change the global question-routing switch |
| `question_route_child` | Change the latch for one exact child |
| `automatic_approvals` | Change automatic approvals or their selected categories |
| `notification_preferences` | Change notification preferences |
| `maintenance_configure` | Change maintenance settings |
| `cache_prepare` | Prepare a cache maintenance action and optionally save a cache limit |
| `cache_execute` | Execute a specific prepared cache action |
| `service_rearm` | Request service ownership rearm |

Unknown names, duplicates and wildcards are refused. Grant only the operations
the owner intends to use. In particular, automatic approvals can allow an
agent to proceed without another prompt. Preparing cache maintenance grants
no execution permission. Execution requires the operation ID, preparation ID
and binding digest from the original prepared cache record.

## Review and apply

Wait for an installation update to finish on the destination. Review checks
the CLI against the executable identities pinned by the running service
(the source and version on older services). An incompatible CLI, a retired
service or a replaced installation can therefore stop the request before
the controller reserves it. Recheck `hgs desktop status --json` and obtain
a fresh review once the installation is current. If a submission has already
started, inspect its outcome before doing anything else.

Use the configured peer alias and the UUID verified during deployment.
Prepare one typed desktop settings request in a private file. For example,
to turn off question routing, supply a fresh, canonical nonzero request UUID
in this shape

```json
{"op":"question_routes","request_id":"51d45030-8f65-45b7-826c-6e17c2de5275","enabled":false}
```

Review the destination, operation and current state. Use the returned
`review` digest as `review` below and keep the original input unchanged.

```sh
hgs @workstation desktop owner-action review --machine "$machine" --json < request.json
hgs @workstation desktop owner-action apply --machine "$machine" --review "$review" --json < request.json
```

The agent must have an explicit instruction for this machine and setting.
Check `hgs self --json` for a current `person_request`. A timer, a forwarded
message or a session without a proven native input cannot authorize a change.
The proof identifies the person's input. It does not interpret its contents
or protect against arbitrary code running as the same user.

The CLI accepts one request object up to 24 KiB. It signs the exact JSON
values, target, request UUID, operation, service configuration and epoch,
review, controller policy and source session identity. The signature lasts
at most 60 seconds and never beyond the source turn's remaining lifetime.
Keep both clocks synchronized. The peer validates the current policy and
review and admits only the signed action. It receives no reusable person
authority and cannot forward it to another computer.

## Check the result

Check the nested `result`, including a possible refusal. A matching receipt
alone does not imply the change succeeded. The controller and peer each
reserve the native request UUID and the originating turn's operation for
that destination. For `question_route_child` each child session has its own
reservation. Changing the same child again requires a new person request.
A timeout, partial failure or lost receipt can consume
those reservations. Inspect the original result and current setting before
any new request. Never retry an uncertain change with another UUID. Keep
the reservation records across restarts, upgrades and controller rotation.
