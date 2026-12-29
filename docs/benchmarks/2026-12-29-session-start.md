# Showing a new session in a warm catalog, 2026-12-29

## Question

The [membership trials](2026-12-29-mac-membership.md) added bindings
outside the normal publisher. Those additions took up to 7.30 s to
reach a current directory witness on installed Dev 6618. Could an
ordinary launch leave the person waiting that long?

Yes, even on Linux. A missing row had no slot for a live refresh.
The replacement listing could still be waiting for publication or
for its next allowed start after a slow walk. That wait and the walk
itself could continue well after the new binding was in the index.

## Method

Use the release CLI with [session-start.py](../../scripts/bench/session-start.py).
Each trial starts its own home, tmux server, index worker and desktop
service. One live anchor establishes an open journal. Saved sessions
have separate short transcripts. After the anchor and all saved rows
are present, each launch uses `hgs codex p --new -n TAG -d --launch-id UUID`
with the scripted test agent. Even-numbered launches follow an atomic
presence write. On Mac the driver waits for a new marker before the
240 ms pause. A callback can beat the launch.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 8 --rounds 4
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 10000 --rounds 10 --settle 17
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 10000 --rounds 4 --hold-receipt-ms 190
xvfb-run -a -s '-screen 0 1600x1080x24' python3 -B scripts/bench/session-start.py \
  --hgs "$cli" --gui "$gui" --saved 10000 --rounds 4
```

All times start just before dispatching the CLI. The service-only
runs check one launch receipt and its exact run key in the complete
visible desktop generation. A previous row can remain visible during
a reconnect. The driver reports the source generation at dispatch
and delivery, and samples loss of completeness separately. The index
time is the first ready snapshot with
the matching idle run, activity and binding stamp. The two observations
can occur in either order. The driver polls at roughly 5 ms intervals.
After each launch the final driver also checks previously seen keys
and names at 100 ms intervals while waiting for other launches and
during the settling interval. Brief transitions can evade polling.

The optional client starts before each timed launch. The service
catalog is warm. The driver allows two seconds after the client probe
starts, so client startup can still overlap the measurement. The existing
[WebKit probe](../../client/src/perf/liveStatus.ts) selects the new row
and reports the first of two consecutive animation frames with its
visible badge inside the viewport and passing the hit test. This covers
a real window on a virtual display. It excludes time in the creation
dialog, model startup on a real account and physical display latency.
The driver records the first application time and, if the triggering
batch contains the exact key, its receipt, decode and apply start.

## Control and first iteration

Each Dev 6618 service-only control used four launches with 10,000
saved sessions. On Arch, host CPU pressure during individual samples
was 1.05–1.90% and I/O pressure was 0.27–1.87% (Linux PSI some).
On Mac the one-minute load average was 4.7–5.0. These metrics describe
the host and cannot isolate a particular process.

| Host | CLI return | Confirmed idle binding | Index | Desktop row |
| --- | ---: | ---: | ---: | ---: |
| Arch | 204–229 ms | 341–368 ms | 510–737 ms | 1,892–5,511 ms |
| Mac | 488–512 ms | 731–763 ms | 1,186–3,051 ms | 5,579–11,940 ms |

The first candidate handled journal hints between walks. Three Mac
launches reached the desktop in 825–1,075 ms. The fourth took 14,633 ms,
including an interval with five generation copies due to a delayed
feed. Its index observation was at 3,579 ms. That timing alone cannot
identify the exact point where the hint was missed. The first
implementation had no opportunity to deliver a new row during a walk.
The second iteration also checks hints during a replacement and
prevents an older listing from undoing a verified addition.

## Arch results

The second iteration on the Dev 6618 base kept the same generation
copy policy. With eight saved rows, four launches took 292–412 ms to
the service. With 10,000 saved rows, ten launches took 429–638 ms.
All ten were present after a further 17 s of settling. The index
observation reached 1,297 ms. Host CPU pressure on the large fixture
ranged from 1.21% to 6.96%, with I/O pressure up to 1.14%. Some trials
overlapped other build activity.

In a separate pair the client was fixed at Dev 6620. The CLI candidate
ran first, then the Dev 6620 CLI. Dev 6620 includes an unrelated
extension change. Each side ran four launches with 10,000 saved
sessions. The median is the midpoint of the two middle observations.

| CLI | First visible frame in launch order, ms | Median | CPU pressure | I/O pressure |
| --- | --- | ---: | ---: | ---: |
| Second iteration | 855, 668, 807, 750 | 778 ms | 0.96–1.84% | 0.12–1.25% |
| Dev 6620 | 2,336, 2,536, 3,075, 3,841 | 2,805 ms | 1.01–5.63% | 0.19–0.76% |

The earlier Dev 6618 window pair ran in reverse order. Three control
launches took 2,759–4,243 ms versus 697–804 ms on the first iteration.
The small samples check the effect of this path and cannot establish
a production percentile.

## Late evidence

The second iteration on Mac still had a long tail. Six of eight
launches with 10,000 saved sessions reached the service in 795–1,082 ms.
The other two took 6,555 and 14,146 ms. Their matching index observations
were 3,613 and 1,453 ms. With eight saved rows the service took
416–2,516 ms. These trials ran with a one-minute load average of 5.5–8.4.

In another ten launches under concurrent compilation, polling the
fixture journal showed one new event per launch. In some cases it
was visible before the confirmed idle binding. Two runs took 18.53
and 20.80 s to the service. They also overlapped feed recovery. These
measurements alone cannot attribute a specific slow run to a missed hint.

To isolate that possibility on Arch, the driver moved the fixture's
launch receipt aside after the CLI returned and restored it 190 ms
after it saw the idle binding. The binding and journal were unchanged.
With the earlier single attempt and 10,000 saved sessions, the proof
was back at 548–558 ms but delivery took 2,120–5,985 ms. The final
iteration retains a bounded second chance on the next pulse. Both
attempts require the same live identity and original receipt.

## Bounded retry on Arch

With the same delayed receipt, four launches reached the service in
565–839 ms. Each followed the corresponding release of evidence at
550–579 ms. Host CPU pressure was 2.08–4.19% with the retry and
1.97–3.05% without it.

Two more pairs used a fixed Dev 6620 WebKit client on 10,000 saved
sessions, five ordinary launches per process. Each candidate series
preceded its control. The last control overlapped a large increase
in host load. Separate pairs keep this visible.

| CLI | First visible frame in launch order, ms | Median | CPU pressure |
| --- | --- | ---: | ---: |
| Candidate 1 | 1,436, 818, 811, 827, 855 | 827 ms | 1.14–5.68% |
| Dev 6620 1 | 2,242, 2,392, 2,444, 2,766, 3,373 | 2,444 ms | 1.34–5.03% |
| Candidate 2 | 2,065, 1,349, 888, 754, 994 | 994 ms | 2.51–7.13% |
| Dev 6620 2 | 3,205, 4,374, 3,284, 5,555, 10,696 | 4,374 ms | 1.91–38.65% |

Across all ten per side the medians were 872 and 3,244 ms to a frame,
605 and 2,982 ms to the service. In the slowest candidate sample the
service already had the row at 768 ms. The remainder is downstream of
that observation. In the slowest control the CLI itself took 643 ms,
the index 2,082 ms and the service 10,193 ms. I/O pressure stayed
below 0.6% throughout these pairs. The samples do not establish the
effect size under sustained CPU saturation.

A separate five-launch diagnostic run captured the client stages.
Four frames took 752–1,378 ms. In the fifth, at 48.24% CPU pressure,
the desktop had the correct row at 1,185 ms. The client observed the
row with the expected catalog size at 7,144 ms and the first visible
frame at 7,811 ms. This observation lacked a matching batch timestamp.
The gap can include completion of the initial client catalog. It cannot
be assigned to transport, JSON decoding or WebKit alone.

A separate service-only run at 10,000 saved sessions kept all 20 new
keys visible at the polling points and for 17 s of further checks.
The median was 570 ms and the range was 399–1,304 ms. CPU pressure
varied from 0.83% to 22.20%. Every launch interval still contained
a saved generation copy. Early display does not reduce that background
work.

## Mac desktop service

The same bounded retry on Mac took 458–590 ms for four launches
with eight saved sessions. With 10,000 saved sessions, eight of twelve
took 778–1,016 ms. The remaining four took 5,684, 5,821, 5,922 and
14,306 ms. The longest overlapped a feed restart and a directory
census. The exact idle binding was indexed at 3,563 ms in that trial.
All twelve keys retained their names at the polling points, including
16 s after the last launch. The screen was locked, so these Mac samples
do not establish a visible frame time.

A separate diagnostic build logged only Watch process, pulse, walk
and delivery timing in the temporary fixture. All three slow launches
out of fourteen crossed a Watch process replacement (7.02, 13.70 and
15.86 s). All eleven without a replacement arrived in 738–1,200 ms.
A failed listing preceded each replacement. A new Watch cannot emit
an early addition until its first complete snapshot is delivered.

Logging the listing error in a second isolated run identified a
specific trigger. The canonical writer held the lock past the 250 ms
page wait. The original cut still passed its check, so Watch reported
a catalog error. The desktop fleet invalidates that source and starts
a new Watch. The traced launch took 28.93 s, including multiple
unsuccessful initial listings. This confirms one failure mode and
does not identify the cause of every historical reconnection.

The fix keeps the first-snapshot timeout. Only a replacement worker
can wait up to another 500 ms for release after checking the original
cut. Seeing a release always discards that walk. The worker must
start a fresh one. An unchanged catalog with a stuck writer still
reports the error. A gated test holds the actual lock during a
replacement and checks both outcomes, including ping and delivery
on the original stream.

## After the writer fix

On Mac with 10,000 saved sessions all fourteen ordinary launches
reached the complete desktop catalog in 771–1,065 ms (median 889 ms).
The index took 1,173–3,664 ms. The local source generation stayed at
one, with no incomplete observations, including a trial with an index
feed restart. Previously delivered keys retained their names at every
check, including 16 s of settling. One-minute load was 6.7–8.9.

On Arch with 10,000 saved sessions, five launches took 459–759 ms to
the service and 729–4,577 ms to a visible frame (median 794 ms). The
source generation also stayed at one. CPU pressure peaked at 44.05%
on the first launch, when the client observed the full row count with
the new key at 4,290 ms and the first visible frame at 4,577 ms.
The other four frames took 729–996 ms. A warm service does not
guarantee that a newly opened window has finished loading the list.

The next client measurement should record completion of the initial
catalog separately and compare launching during that load with
launching after the client is ready. Keep tracking writer timeouts,
source generation, host pressure and generation copies independently.
