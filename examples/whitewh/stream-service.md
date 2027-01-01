# Keep a Free stream running after closing the terminal

Use the [Linux source operator](control.md) with a reviewed installation
and an **approved, open Free phase**. A user service can continue to
schedule work while your desktop session stays open. It does not need
a terminal, a system service, administrator access or a desktop registry
entry. The kit installs nothing. Logging out, restarting the computer or
stopping your user manager may interrupt it.

The service drives the same `control.py watch --until-done` coordinator.
It can start sessions and send instructions for **all approved work in
this installation**, including other approved phases and new intake. It
has the team's existing budget and grant. It cannot answer prompts, run
a build, approve a gate or stop an agent. If you have an
[automatic build with prior edits](auto.md), keep its own coordinator
and file checks.

## Review one run

From the verified kit root in Bash, set `OPERATOR` to the canonical
private directory and `GENERATION` to the UUID returned by
[installation](control.md). Keep the same kit, account, CLI and working
folders throughout the run. Confirm the current phase, members, tasks,
budget and grant expiry. Choose an absolute end time within that grant
and no more than 24 hours ahead.

```bash
umask 077
service=$(realpath examples/whitewh/stream_service.py)
control=$(realpath examples/whitewh/control.py)
python=$(realpath "$(command -v python3)")
"$python" -IB "$control" status --operator "$OPERATOR"
until_time=$(date -d '+15 minutes' +%s)
team=(--operator "$OPERATOR" --generation "$GENERATION")
plan=("${team[@]}" --until "$until_time")
"$python" -IB "$service" plan "${plan[@]}"
```

Compare `sessionScope` to the operator's `scopeSha256`. Review the team,
phase, installation and database identity, deadline and previous run. Planning takes no
page offer and contacts no session owner. Copy the new `scopeSha256` to
`REVIEWED_SHA256` only after deciding to run. This approval works once.

## Start under your user manager

Use a Linux user manager that already has the environment and access
needed for the approved CLI and any SSH routes. Keep credentials out of
the unit and command line. Review the following transient unit before
launch. It runs one foreground process with no restart, no automatic
forced kill and no service output in the journal. Ordinary systemd unit
metadata can include the operator path and approval reference.

```bash
run=("${team[@]}" --scope "$REVIEWED_SHA256")
systemd-run --user --collect --service-type=exec --expand-environment=no \
  --unit="whitewh-stream-$GENERATION-${REVIEWED_SHA256:0:12}" \
  --property=Restart=no --property=KillMode=mixed --property=SendSIGKILL=no \
  --property=TimeoutStopSec=infinity --property=UMask=0077 \
  --property=StandardInput=null --property=StandardOutput=null --property=StandardError=null \
  -- "$python" -IB "$service" serve "${run[@]}" --until "$until_time"
"$python" -IB "$service" status "${run[@]}"
```

Other supervisors can invoke the same `serve` command directly, with
standard input disconnected, automatic restart disabled and SIGTERM
addressed only to the foreground service. Do not run both launch methods.
The manager starting a process does not confirm admission. Check the
matching scope with `status` after startup. If an earlier terminal record
is still visible, wait and check again. A competing `run`, `watch`,
`auto.py watch` or second service cannot acquire the coordinator.

## Pause, inspect and stop

After reopening a terminal, reconstruct `team` and use `status` with that
array to read the latest scope. Verify it against the original approval
before reconstructing `run`. Each change requires the exact `revision`
from the latest status. The numbers below assume a new service and no
other control requests.

```bash
"$python" -IB "$service" status "${run[@]}"
"$python" -IB "$service" pause "${run[@]}" --revision 0
"$python" -IB "$service" status "${run[@]}"
```

`requested` is the recorded instruction. Wait for `status` to become
`paused` before relying on it. An in-progress cycle may finish recording
its receipts first. The ordinary watcher checks between cycles, including
idle polls and receipt backoff of up to eight seconds. Owner calls may
take longer. A paused service keeps the coordinator, checks for a control
every second and still honors the original deadline and grant expiry.
You can inspect the page, check the audit or submit approved intake.
Outstanding agent work can continue. The provider's **Pause assignments**
is a separate team decision that can end the watch.

```bash
"$python" -IB "$service" resume "${run[@]}" --revision 1
"$python" -IB "$service" status "${run[@]}"
"$python" -IB "$service" stop "${run[@]}" --revision 2
"$python" -IB "$service" status "${run[@]}"
```

To stop directly while paused, use the paused revision. A lost control
reply calls for another status read. A stale revision cannot apply the
same instruction again. A normal stop leaves the grant, queue and agents
intact. To close intake and finish pending work, choose **Close intake**
in the team instead. For immediate grant suspension use the
[operator's revocation procedure](control.md#stop-and-remove).

## Read the result and recover

The operator retains one service snapshot with at most 16 KiB of progress.
Every approval binds the previous one in that generation. A fresh
installation generation requires its own approval, and controls for an
old generation cannot operate its successor. Read `progress` for the
latest redacted counts and `progress.stop`
on completion. `updated` records a state or progress change. It can remain
unchanged during a long idle period. Keep status private.

| Status | Meaning |
| --- | --- |
| `absent` | No launch recorded. Check the supervisor and exact installation. |
| `running`, `paused` | Service holds its lease. Compare `requested` and `revision`. |
| `finished` | Check `progress.stop` for `stop`, `signal`, `deadline`, `done`, `gate` or another [watch result](control.md#watch-approved-work-in-the-foreground). |
| `unknown` | The service lease ended without a final report. Review the original run. |
| `interrupted` | Recovery closed the service record. Individual work outcomes remain separate. |

If the service exits unexpectedly, inspect the original operator status,
audit and any [unresolved input](control.md#lost-replies-and-private-audit).
Check individual session receipts and [recovery decisions](recovery.md).
Use the original scope for the interrupted run.

```bash
"$python" -IB "$control" status --operator "$OPERATOR"
"$python" -IB "$control" audit --operator "$OPERATOR" --limit 20
"$python" -IB "$service" recover "${run[@]}"
```

Recovery requires both the service and coordinator leases to be free.
It retires only that run. It never schedules work, retries a delivery or
asserts success for an uncertain operation. Keep the operator database and
`stream.lease` together. Never delete or replace them to clear a lock.
To continue after any terminal result, review the situation and make a
new plan with a new approval.
