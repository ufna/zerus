# Connect WhiteWh to a Linux or macOS build worker

Use this route for an uncached full build and its complete suite list on
another computer. The operator reviews one proposal. The extension sends
the approved source, checks the worker plan, starts one measurement and
looks up its receipt automatically. No Zerus changes or new listening
service are required.

## Set up once

Use the same reviewed kit on a Linux controller and each worker. These tools run with
the local operator's rights. Only the recipe steps run in the
[build sandbox](runner.md#isolation). Choose a trusted worker allowed to
see the full committed source, including files outside the affected set.
Keep secrets out of the source and build recipe.

1. Prepare the [worker directory and pool](worker.md#set-up-the-worker).
   Record its `workerSha256` and `platform` through a trusted channel. Review the same
   [recipe](runner.md#write-the-recipe) on each side. Disable both caches.
   The [macOS worker](worker.md#macos-recipes) supports a single-source
   C build, native tests and isolated Python commands.
   The worker keeps its own copy outside the checkout, kit and worker
   store, under a private directory. Use absolute paths without symlinks.
2. On the worker, put `worker-link.json` next to `worker_link.py`. Keep
   this local file out of Git and exported kits. The account running the
   endpoint must own the file and recipe. Set file modes to 0600 and
   private directories to 0700. This example requests one pool slot
   and allows 30 seconds in the queue. Replace the paths and recipe
   digest with the values you checked locally.

```json
{
  "version": 1,
  "root": "/srv/build/worker",
  "recipe": "/srv/build/approved/release.json",
  "recipeSha256": "REPLACE_WITH_THE_SHA256_OF_THE_RECIPE_FILE",
  "slots": 1,
  "wait": 30
}
```

3. Use a dedicated SSH alias. Verify the computer's host key and
   noninteractive access independently. Have the administrator restrict
   this connection to the worker program. With a trusted existing
   account, a private operator SSH profile can select the same program
   using `RemoteCommand`. Reserve standard output for the protocol.
   For example, on the operator computer:

```text
Host team-build
    HostName builder.example.org
    User worker
    RemoteCommand /usr/bin/python3 -IB /srv/build/kit/examples/whitewh/worker_link.py
```

Pass the absolute path of this private file as `--profile`. The profile
must be outside checkouts with mode 0600. The reviewed scope records
a digest of that path and file. With the default SSH configuration,
omit `--profile`. The operator trusts SSH configuration, any includes,
account settings, known hosts and the worker administrator. Directory
hashes identify the chosen pool and store. SSH authenticates the
computer. Keep the alias, computer and its SSH configuration stable until
settlement. The client requires batch mode and strict host key checking
and disables connection sharing, agent forwarding, X11 and port forwards.

## Review and send

Use the current Build ticket. Set `PLATFORM` to `linux` or `macos`.
Choose a private empty transfer directory
outside every checkout and the operator. Set `HEAD_OID` to the full
commit ID and `UNTIL` to a Unix timestamp within the installation
deadline and the next 24 hours. Allow time for transfer, queueing,
execution and two receipt reads.

```bash
umask 077
mkdir -m 700 -- "$OUT"
tool=examples/whitewh/link.py
job=(--operator "$OPERATOR" --ticket "$TICKET" --repo "$REPO"
     --head "$HEAD_OID" --recipe "$RECIPE"
     --alias team-build --profile "$PROFILE" --worker "$WORKER_SHA256" --platform "$PLATFORM"
     --slots 1 --wait 30)
transfer=(--until "$UNTIL" --folder "$OUT")
python3 -IB "$tool" plan "${job[@]}" "${transfer[@]}"
```

Planning stays local. Review the installation, task, attempt, source,
worker, platform, route, recipe, full suite list, limits and expiry. Set `APPROVED`
to the returned `scopeSha256`. A person or a trusted automation can then run

```bash
python3 -IB "$tool" send "${job[@]}" "${transfer[@]}" --scope "$APPROVED"
```

The single-worker form defaults to Linux when `--platform` is omitted.
The client checks the endpoint before reserving a request. It prepares
the archive locally, checks the worker again, revalidates the gate and
streams a verified private copy. The worker receives a single request
and the committed tree. The recipe, operator database, credentials,
session names and raw Build ticket stay local.

The controller verifies the exact worker plan against the request,
source counts, ordered steps, limits, worker runtime and pool allocation.
It records the plan digest and worker platform under the original
reservation before it confirms execution. The worker checks its local
policy again after any queue wait. The controller checks a fresh
worker status over the approved channel before notifying the team.

## Select an available worker

To let the operator choose among trusted workers, create a private
mode-0600 file outside every checkout with 1–8 entries. Pin each
worker identity and platform independently. Use a distinct SSH alias
for every worker. Each entry can include its own `profile`, `slots`
and `wait`, with the same defaults and restrictions as a single worker.

```json
{
  "version": 1,
  "workers": [
    {"alias": "build-west", "platform": "macos", "workerSha256": "REPLACE_WITH_WEST_ID", "profile": "/srv/team/build-ssh"},
    {"alias": "build-east", "platform": "macos", "workerSha256": "REPLACE_WITH_EAST_ID", "profile": "/srv/team/build-ssh"},
    {"alias": "build-lab", "platform": "linux", "workerSha256": "REPLACE_WITH_LAB_ID", "profile": "/srv/team/build-ssh"}
  ]
}
```

In the preceding commands replace the `job` array with

```bash
job=(--operator "$OPERATOR" --ticket "$TICKET" --repo "$REPO"
     --head "$HEAD_OID" --recipe "$RECIPE"
     --workers "$WORKERS" --platform macos)
```

Planning still stays local. Review the entire ordered list and the
requested platform. Sending reads greetings only from approved workers
of that platform. It checks worker identity, actual OS, recipe digest,
toolchain availability, kit runtime and queue settings. The worker
reports immediately available slots without entering its queue or
removing abandoned markers. An earlier waiter has priority.

The controller chooses the worker that would have the most slots left
after taking this job. The first entry wins a tie. If no approved worker
matches, all are unavailable or none has room, the command returns 1
with `status=waiting` and a reason. The ticket stays open. Check its
status and repeat with the same approval while the inputs are current.

Once selected, the request binds one worker, one platform and the
reviewed list's approval digest (`selectionSha256`). Only that worker
receives source. Capacity is a hint, and the worker still acquires its
normal FIFO lease. If the pool fills in the meantime, the configured
`wait` applies. Every interruption or unknown result after reservation
stays with the selected worker. Recovery with the same list reads only
that worker. You can also supply its exact original single-worker options.

## A connection was lost

Inspect the original ticket. Never repeat a send after reservation.

```bash
python3 -IB examples/whitewh/runner.py status --operator "$OPERATOR" --ticket "$TICKET"
python3 -IB "$tool" recover "${job[@]}"
```

Recovery can read a saved receipt or query that one worker and settle
a verified measurement. It cannot upload or start a build. A missing
plan, missing result, changed scope, expired deadline or revoked grant
leaves an unresolved reservation. A manual [offload](offload.md)
settlement cannot substitute for this channel. A local receipt without
a confirmed notification remains subject to [runner recovery](runner.md).
Exit 0 means an applied pass, 1 means a failed measurement or unresolved
notification, and 2 means to inspect the original ticket.

The operator serializes admission for source disclosure and again for
execution with revocation. A later revoke cannot recall a transfer or
execution already admitted. This route does not copy local overlays or
assets, share compiler caches or discover workers outside the approved
list. Use separate storage for each worker and keep its journal
until every request has been investigated.
