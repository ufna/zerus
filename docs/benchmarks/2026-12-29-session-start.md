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

## Free-name admission and delivery

The launch command checked the archives and read every terminal binding
before asking whether the requested name had an owner. In an isolated
10,000 saved session fixture with one live anchor, tracing just the
Arch Dev 6644 launcher gave 90,175 trace lines for a real launch and
90,153 for a dry run. The same traces after the change gave 111 and 89.
The filter was `strace -ttt -T -e trace=%file,getdents64,read,wait4,clock_nanosleep,fsync,fdatasync,flock`
without following children. Use the counts for attribution only.

The writer lock still recovers renames first. The same terminal
occupancy check covers the routed label file and the ID layout. Only
proven vacancy skips the archive and binding inventories. An occupied
or uncertain name still takes the reconciliation path, followed by a
second check because a clean exit may have released the name. The
runner still checks replacement before writing. A lookup for a free
name no longer archives unrelated exits. Listings still reconcile them.

With 8, 1,000 and 10,000 saved label-path records, median dry-run
latency on Arch went from 13.3, 31.4 and 213.3 ms to 9.8, 8.5 and
8.9 ms respectively. Each size used eight trials per binary in the
same private home. A large ID manifest, a bounded fallback scan of
the ID layout, many outstanding launch receipts and repeated titles
are separate costs outside this fixture.

### Paired runs

Run the candidate service and worker once and alternate the launch
command within that same warm roster. The control was Dev 6646 on
Arch and Dev 6644 on Mac. The candidate was built against Dev 6644.
The intervening change left the Unix admission path unchanged.

```sh
python3 -B scripts/bench/session-start.py --hgs "$candidate" --control-launcher "$control" \
  --saved 10000 --rounds 16 --settle 5 --stages
```

The order is ABBA BAAB twice, with A the control. Each block of four
adds 0, 75, 150 or 225 ms before the trial to sample different pulse
phases. Both arms include four presence writes. The optional profile
uses up to 20 preselected launch UUIDs and reports only the trial
number and timing for the first matching local catalog delta. A missed
delta fails the staged run. The driver independently checks the
receipt, original run key, name, visible generation and idle row.

Medians in ms from dispatch, eight launches per arm. Watch is the
time the desktop reader received the frame, reconstructed from the end
timestamp and monotonic queue and write durations. Desktop is the first
successful read of the visible row. Polling and host clock precision
limit comparisons of nearby timestamps.

| Host and launcher | CLI | Binding | Idle | Watch | Desktop | Desktop range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Arch control | 243 | 317 | 382 | 608 | 611 | 469–711 |
| Arch candidate | 16 | 91 | 154 | 324 | 327 | 233–556 |
| Mac control | 505 | 657 | 762 | 962 | 965 | 823–1,790 |
| Mac candidate | 52 | 198 | 310 | 497 | 501 | 375–613 |

All 32 launches retained their keys and generation at the checks.
Candidate median service queue and write times were 0.24 and 0.67 ms
on Arch, 0.15 and 0.92 ms on Mac. The slowest Mac write was 11.79 ms.
The Mac index still lagged. Median certification took 2.76 s in the
control and 3.28 s with the candidate. A current index was unnecessary
for delivery of each verified launch. These small samples only support
a speedup in admission and delivery.

Arch host CPU PSI some ranged from 1.28–6.78% for the control and
1.01–9.77% for the candidate. One-minute Mac load was 4.5–5.3 and
4.4–5.2 respectively. In a separate pair of four-launch Arch candidate
runs the busier interval (15–32% CPU PSI some) took 549–849 ms to
the desktop. The quieter one (2–11%) took 294–314 ms. In independent
Mac service runs in ABBA order with four launches each, median desktop
delivery fell from 914 to 474 ms.

### Window scope

On Arch with the Dev 6646 client under Xvfb, the three ready-window
candidate launches reached the selected badge in 574–917 ms. During
opening the service had the row at 373–505 ms, while the probe saw the
selected badge after 2.34–3.09 s. The probe requires the full expected
row count. No exact triggering batch time was available for these three
opening samples. A busy host reached 28% CPU and 35% memory PSI some
in one ready trial. Measure the initial roster and selection separately
before changing Watch cadence or the service write path.
