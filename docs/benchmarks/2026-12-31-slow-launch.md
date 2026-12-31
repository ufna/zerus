# First session events during a large listing

## What to measure

Time the receipt, the first durable event for that session, the idle binding,
the certified idle row, the first service upsert and, in an arrival window,
the first selected badge hit. These are separate observations. A service
upsert can describe an unconfirmed launch. Use desktop_idle to check when
the idle row actually reached the desktop catalog. The index can finish
after the service write. A generation copy by the listing worker does not
by itself imply a visible refresh.

On Dev 6894, delaying the synthetic provider's initial SessionStart by two
seconds caused two copies per launch in six Arch and four Mac service trials
with 10,000 saved sessions. None of the 22 zero-delay controls copied rows.
For two Arch and four Mac launches an extra observation at 1.5 seconds
found a matching unknown binding, no journal entry for that identity and
one missing_base copy already recorded. After the first event the worker
also recorded unsupported_change. Both observations had the receipt.
Do not infer a missing receipt from the counter alone.

An unconfirmed row used to outlive the worker's bounded wait and fail the
live insertion check. The next update failed the live-to-live check because
its predecessor was unknown. The two new admissions separately prove the
original pinned launch and its first idle conversation. Both go through
the existing writer journal, transaction, coverage, directory and delivery
checks. The older cursor retains absence or the preceding unknown seed.
Only the verified live path can publish a confirmed launch early.

## Watch

On Arch with a 250 ms provider delay, eight of ten service trials took
over 200 ms from the first observed event to service intake, compared with
none of ten zero-delay controls. No trial in either arm copied rows. A
diagnostic trace found a receipt check ending at the next ordinary pulse
while a replacement was still queued. An event arriving in the resulting
gap had to wait for the following pulse. The trace identified ordering
only. Timing comparisons use release binaries without diagnostic logging.

Receipt checks can now span that pulse. They use the existing journal
version and bounded name lookup without consuming the ordinary cursor.
Empty checks keep the original deadline. A missing receipt after an
already-live binding is a separate ordering. A single worker retry can
wait outside the gate and must read and validate the binding again.

## Qualification on December 31

The control was Dev 6904. The candidates were release CLI builds from
`cc260e052` with the listing and Watch changes. On macOS we ran the
control, then the first candidate, using identical delays and dispatch
order. The 10k run started at offset two in the eight-delay sequence
below. A separate observation at 1.5 s checked the unconfirmed binding
and counters in the 2 s runs. All 48 service trials passed the host
guard. The table gives medians in milliseconds, with control first.
The delayed group combines 250, 500 and 2,000 ms in equal proportions.

| Saved | Agent | Starts per version | Starts with copies | Idle to certified index | Worker CPU |
| ---: | --- | ---: | ---: | ---: | ---: |
| 10,000 | immediate | 4 | 0 / 0 | 86 / 86 | 60 / 45 |
| 10,000 | delayed | 12 | 12 / 0 | 695 / 85 | 610 / 85 |
| 50,000 | immediate | 2 | 0 / 0 | 62 / 81 | 50 / 40 |
| 50,000 | delayed | 6 | 6 / 0 | 5,064 / 86 | 3,905 / 85 |

This removes a repeatable background cost. In the 50k delayed group,
the desktop catalog already contained the idle row at a median of 974 ms
from dispatch on the control and 882 ms on the candidate. Do not equate
index savings with time to display. The immediate groups are small and
provide no evidence of a speedup.

The initial receipt retry woke on any native event. With the receipt
hidden until 190 ms after idle, all eight 10k Arch runs still copied
the catalog. Poll tracing showed a wake within the first 25 ms slice.
The final retry retains every drained hint and its input charge. Only
loss, a second key or the wait and input limits end the retry early.
All eight repetitions avoided copies. Compilers were active during this
diagnostic, so it only tests the fallback and delivery.

On Arch we ran 10k service blocks in candidate, control, control,
candidate order. The second pair starts at the third delay. Of 32
launches in complete blocks, 31 passed the guard. The worker copied
120,046 rows in the control blocks and zero in the candidate blocks.
The times below are medians in milliseconds for clean launches only.

| Delay | Control / candidate count | Idle to certified index | Event to service intake | Worker CPU |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 4 / 4 | 3 / 6 | 44 / 56 | 20 / 20 |
| 250 | 4 / 4 | 6 / <1 | 70 / 46 | 30 / 20 |
| 500 | 4 / 4 | 149 / 19 | 157 / 60 | 350 / 35 |
| 2,000 | 4 / 3 | 502 / 65 | 96 / 38 | 725 / 60 |

For the 250 and 500 ms delays combined, three of eight control
observations and none of eight candidate observations exceeded 200 ms
from journal observation to service intake. The zero-delay control
did not reproduce this long wait. The small samples and different
background loads do not establish an improvement for every offset.

Two Arch preflights timed out during builds. Two other Arch blocks
(one per version) stopped after verified delivery without an individual
delta timing, the second during a change to the temporary probe.
We reran both blocks. We also observed desktop source generation changes
between launches on both versions. One candidate trial started with the
source marked incomplete. All previously delivered keys were still
visible at each check. This does not rule out reconnects or a short
visual interruption between observations.

## Reproduction

Run each release in a separate disposable fixture. Pass the same CLI in
both positions for the ordinary dispatch offsets. Repeat in reverse order
and change the starting offset in the delay sequence. The delay flag
affects only the synthetic agent, immediately before its first hook.

```sh
python3 -B scripts/bench/session-start.py --hgs "$CLI" --control-launcher "$CLI" \
  --rounds 8 --saved 10000 --settle 2 --isolated-presence --quiet-host \
  --journal-hint --stages --agent-delay-ms 0 250 500 2000 2000 500 250 0
```

Repeat with 50,000 saved sessions. For the arrival test add
`--gui "$GUI" --window-state arrival` and use
`--agent-delay-ms 0 250 250 0 250 0 0 250`. For receipt visibility omit
the provider delay and use `--hold-receipt-ms 190`. Check malformed and
conflicting evidence separately with the Rust tests. A sleep in the
synthetic provider cannot simulate a mismatched receipt.

Only compare trials passing the [host guard](2026-12-31-window-load.md).
Record failed preflights and missing service deltas separately. A complete
snapshot can deliver a row without an individual upsert. Use
`--optional-stages` instead of `--stages` to retain such a trial after
checking delivery. A missing timing is recorded as `missing_watch_delta`.
Exclude it from the Watch interval. Mismatched events still fail the run.
