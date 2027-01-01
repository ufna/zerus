# Session usage and attention

A trusted Linux operator can take a private reading of one active WhiteWh source
installation. Review the redacted data locally, then export a single offline HTML
file for a phone or desktop. The report has no scripts, external resources, URLs
or operator controls. Open **Reported counters** on a slot for its breakdown.

## Review a phone report in the Linux launcher

Open an active team and choose **Review phone report…**. Check the summary
and destination before choosing **Save report**. The launcher saves one
private HTML file. To view it on a phone, transfer only that file through
an approved channel and open it in a browser. The report is a snapshot.
It sends no alerts, accepts no answers and needs a fresh review to update.

Expand a phase in **Plan and pipelines** to check task numbers, author
slots, attempt numbers, stage order and current status. The report covers
up to eight phases and 64 tasks. A Free phase with an empty queue can
still take work. A pending close names the build that must pass first.
The return count includes repeated returns on a single task and a
return that placed it on hold at the attempt limit.

The report uses fixed labels. It omits custom names, task text, findings,
session identifiers, paths and tickets. Progress, assignments and usage
can still be sensitive. The plan comes from the same verified checkpoint
as the attention counts. If there is no plan checkpoint yet or the route
cannot be displayed safely, **Plan overview unavailable** appears in both
the review and the HTML. A changed installation or a checkpoint change
during collection invalidates the reading.

## Take a usage and attention reading in the terminal

The separate JSON review and export below include usage and attention
only. They preserve the original snapshot format and approval digest.

Use the trusted kit that installed the team and its private operator directory.
Use a separate private folder outside any checkout and outside the operator for
the two new files. Paths must be absolute, canonical and free of symlinks. The
example assumes `OPERATOR` is the directory from [setup](control.md) and
`GENERATION` is its installation UUID.

```sh
umask 077
REPORTS=$(mktemp -d)
python3 -IB examples/whitewh/usage.py review \
  --operator "$OPERATOR" --generation "$GENERATION" \
  --snapshot "$REPORTS/usage.json"
```

The optional generation check rejects a replacement installation. Review the
printed JSON, including the capture time in Unix seconds, remaining operation
budget, attention counts and numbered slots in approved roster order. The
snapshot is private and limited to 32 KiB. It omits session and machine
identifiers, account and model names, role labels, paths, prompts, replies,
task text, grants and raw owner errors. Timing, roster size, usage and alert
counts can still be sensitive.

## Export the reviewed report

Use the `reportSha256` from the exact review you accepted.

```sh
python3 -IB examples/whitewh/usage.py export \
  --snapshot "$REPORTS/usage.json" --expect "$REVIEWED_REPORT_SHA256" \
  --output "$REPORTS/usage.html"
```

Export validates the snapshot and verifies the digest of the final HTML offline.
It never reopens the team or contacts an owner. A changed snapshot or renderer
can require a new review. Both commands publish complete private files without
overwriting an existing path. The digest checks the bytes you reviewed. Keep
the review and the kit trusted. No file leaves the computer automatically.
If the recipient may see this information, transfer only the HTML using an
approved channel and open the local file in a browser. Take a new reading to
refresh it.

## Interpret the numbers

- **Reported tokens** sums the owner-reported total for complete, unique
  conversations. Even a fresh slot may include work outside this team. Existing
  slots can include earlier turns. Subagent usage is excluded. These figures
  cannot establish task usage, a billing period or cost.
- **Coverage** uses all configured slots as the denominator, including slots
  still on demand. A zero is an explicit measurement. A dash means the total
  is unavailable. Partial readings can show a count and stay out of the sum.
  If confirmed origins share an agent and conversation ID, the report omits
  their counters to avoid counting the same work twice.
- **Reported counters** shows just the supplied fields. Input and cache
  counters can overlap, as can output and reasoning. Some owners omit request
  counts. Never add the components to infer a missing total.
- **Attention** counts categories from the [private queue](attention.md).
  Several entries may refer to a single task. Session alerts separately count
  input and approval prompts, errors and attention states. Missing observations
  can hide alerts. Inspect the live private queue or session before intervening.
- **Operator actions left** is the remaining installation grant. It says
  nothing about model quotas, elapsed minutes or the number of tasks left.

## Collection limits

Review checks the private store, active generation, recognized program, route
binding, approved CLI digest and checkpoint. It reads a maximum of 16 slots and
200 team items. It does not execute the guest, pump work or write either WhiteWh
database. Ordinary Zerus inspection may maintain native observation caches.
A busy, changed, expired or unrecognized operator can refuse the collection.
Try another reading when the operator is stable.

Only a confirmed start in the active generation with the matching slot and
checkpoint handle can select an inspection. The host uses the saved local
or remote route and `--expect-machine` for one `inspect NAME --summary` per
eligible slot. A configured remote owner may require network access during
review. Each read has a three-second timeout within a shared 20-second owner
read budget. There is no full-inspection fallback, session launch or retry.
A new provisional session without a conversation ID waits for another reading.
A slot whose receipt belongs to a previous generation stays unverified.

The schema 1 summary must match the tracked name, agent, session, run,
conversation and any pinned account, model and effort. The start receipt
supplies the launch ID, which the summary does not repeat. Unreachable owners,
renames, missing fields and identity changes can leave slots without readings.
Status reflects separate observations near the displayed UTC time. It cannot
certify that an operation is safe to retry.
