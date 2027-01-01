# Measure a full build on a Linux or macOS worker

For an automated handoff, use the [SSH worker link](link.md). The two
routes use the same build gate. Choose the route before issuing a request.
Manual settlement cannot complete a request assigned to the SSH link.

Use [offload.py](offload.py) when the computer hosting the WhiteWh source
operator lacks the selected compiler or needs a separate build queue. A
trusted operator or its automation transports files and witnesses the
worker's decision. No login to Zerus is needed on the build computer.

The controller and worker are trusted by the person granting access.
Use an authenticated channel to identify both computers. Directory and
content digests help detect mix-ups. Reading a digest from an unverified
result cannot authenticate a computer. A worker administrator can read
the exported source. Never send secrets. This path does not install a
network service or grant the worker access to a session.

## Issue one request

Use the same reviewed kit on both sides. Set up [worker storage](worker.md)
and pin its `workerSha256` and `platform` through the trusted channel. Approve a
[recipe](runner.md) separately on each side, with identical bytes and
both caches off. All recipe suites run against a committed HEAD.
Working-copy overlays, external assets and quarantine resets require
the local runner. A quarantined suite blocks this route. Check the
[supported C and Python commands](worker.md#macos-recipes) before
requesting a macOS measurement.

On the Linux controller set `PLATFORM` to `linux` or `macos`,
`TICKET` to the current Build ticket, `HEAD_OID` to
the full commit ID and `UNTIL` to a Unix timestamp in the next 24 hours,
no later than the current installation deadline. Use absolute paths.
Choose a new private directory outside the operator and any checkout.

```bash
umask 077
mkdir -m 700 -- "$OUT"
tool=examples/whitewh/offload.py
build=(--operator "$OPERATOR" --ticket "$TICKET" --repo "$REPO"
       --head "$HEAD_OID" --recipe "$RECIPE")
send=(--worker "$WORKER_SHA256" --platform "$PLATFORM" --folder "$OUT" --until "$UNTIL")
python3 -IB "$tool" plan "${build[@]}" "${send[@]}"
```

Check the roster approval, generation, task and attempt, source,
snapshot, tool arguments, expected results, worker, platform and expiry. Set
`APPROVED` to this controller plan's `scopeSha256`.

```bash
python3 -IB "$tool" issue "${build[@]}" "${send[@]}" --scope "$APPROVED"
```

Check the successful response. Only then transfer `source.tar` and
`request.json` into a fresh private directory on the pinned worker.
Keep its recipe separate. Never transfer the operator database.
Follow [worker planning and measurement](worker.md) and check the
worker plan against the exact issued request, including the platform and
full ordered suite list. Omitting `--platform` selects Linux. A reservation
consumes the original Build ticket, even if a
file transfer or process fails. Never issue it again. A copy already
delivered to the worker may run until its deadline after the controller
closes. Revocation prevents a new acceptance on the controller.

## Verify the result

Obtain the worker plan's `scopeSha256` and the original `status` response's
`evidenceSha256` directly through the trusted worker channel. Save its JSON
result in a private file with mode 600. The controller checks the original
scope, platform, repository, generation and outstanding Build before publishing the
outcome. Keep the approved checkout and kit unchanged until it finishes.

```bash
python3 -IB "$tool" settle "${build[@]}" --receipt "$RESULT" \
  --worker-scope "$WORKER_SCOPE" --evidence "$WORKER_EVIDENCE"
python3 -IB examples/whitewh/runner.py status --operator "$OPERATOR" --ticket "$TICKET"
```

An applied pass returns 0. A recorded failure or unresolved notification
returns 1. Refused or interrupted calls can return 2. Inspect the original
ticket on uncertainty. If a recorded notification lost its reply,
use the [runner recovery procedure](runner.md). A repeated settlement of
the same receipt reads the record. It never schedules a second execution
or a second notification. A confirmed failure follows the provider's
normal correction policy. Keep requests without conclusive evidence
unresolved. A received pass is only one part of a [local release](publication.md).
