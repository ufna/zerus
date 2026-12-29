# Waiting for macOS index delivery, 2026-12-29

## What stalled

The [window and index trial](2026-12-29-window-index.md) found long
delays even in a separate native marker probe. Repeating that probe on
the same Mac took 316 ms to start the stream. Five writes took 0.5–3.5 ms.
The callbacks arrived after 1.62, 3.23, 3.52, 2.15 and 2.60 s. Four
exceeded the worker's previous two-second threshold. The system event
daemon occupied a core during the measurements. The probe does not
identify the cause of the daemon load.

After processing the last dirty row, a scan could keep opening the
writer and committing the same cursor with a 1 ms pause between empty
steps. A timeout then discarded that progress. The worker marked
coverage unavailable, backed off for two seconds and had to discover
the roster again on a new stream. Even the test for journal eviction
could report this as a failed trim after the journal was within budget.
That test now checks the underlying error first.

The worker now waits on the existing callback queue **after** committing
the cursor and releasing the writer. Each pause ends on queued work,
stream loss or 160 ms, within eight seconds of the original marker.
There is no wait while projecting rows. A wakeup is only a scheduling
hint. The next step still has to verify the database, process events,
check the directories and see the expected marker. A new key can
return the scan to projection. A dropped stream still forces discovery.

## Reproduction

Use the same driver with both release CLIs. Keep each fixture in its
own temporary home. The Mac screen may be locked for service-only runs.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 10000 --rounds 4 --settle 5
python3 -B scripts/bench/listing-membership.py --hgs "$cli" --overlap --rounds 3
```

The first launch reports a separate `startup` sample. Times start
after fixture generation, immediately before starting the private
worker. The first non-null cut in its counters identifies committed
publication. The complete desktop roster with the expected anchor
identifies catalog readiness. Both are observations from the driver
after connecting to the service. Startup worker CPU and cumulative
work include the settling second before the first launch. Per-launch
worker CPU excludes other processes and includes the 700 ms identity
check after the launch completes. These measurements do not time a
visible frame.

## Mac results

The control was installed Dev 6636 (`1bacb92bb`). The local release
candidate used that same source plus the scan change. Each cold pair
started two private workers together with eight saved sessions each.
The driver checked every expected source in the complete generation
with a current root stamp. It polled at 70 ms intervals after the
worker announced itself. CPU is for the worker process alone.

```sh
for i in 1 2 3 4 5 6
do
  python3 -B scripts/bench/listing-membership.py --hgs "$candidate" --control "$control" --rounds 0
done
```

| Pair | Control ready ms | Candidate ready ms | Control CPU ms | Candidate CPU ms |
|---|---:|---:|---:|---:|
| 1 | 8,088 | 10,859 | 2,760 | 480 |
| 2 | 5,237 | 5,189 | 1,640 | 130 |
| 3 | 7,747 | 3,783 | 2,860 | 130 |
| 4 | 12,091 | 5,451 | 4,540 | 190 |
| 5 | 10,187 | 7,245 | 3,750 | 290 |
| 6 | 5,010 | 5,036 | 2,140 | 160 |
| 7 | 3,346 | 2,995 | 1,850 | 130 |
| 8 | 1,046 | 1,063 | 370 | 70 |
| 9 | 5,868 | 5,877 | 1,870 | 130 |
| 10 | 7,120 | 7,139 | 2,620 | 240 |
| 11 | 5,704 | 5,669 | 2,100 | 160 |
| 12 | 6,398 | 6,441 | 2,160 | 260 |
| Median | 6,133 | 5,560 | 2,150 | 160 |

Worker CPU fell in all twelve pairs. The candidate was ready first in
six. The first six pairs had median wall times of 7,918 and 5,320 ms.
In the next six the medians were 5,786 and 5,773 ms. Even eight
sessions could take seconds to certify.

The native tests also showed that the stream sometimes reported the
creation of the fixture's initial `renames` directory after registration.
The worker required a new stream and marker as for any other control
change. A single cold restart could consume the test's ten-second
setup window before the scenario began. The fixture now allows one
additional marker window only on an observed cold feed restart. It
still requires the exact published cut. Warm reads get no such extension.

Two concurrent `session-start.py` runs each used 10,000 saved sessions.
Both recorded a stream start and a feed restart during startup. The
first index publication was at 1,685 ms on the control and 1,661 ms
on the candidate. Both desktop rosters were complete at about 4,921 ms.

| Four launches after startup | Control | Candidate |
|---|---:|---:|
| Worker CPU ms | 6,290 | 5,420 |
| Missing-key censuses | 2 | 2 |
| Snapshot rows copied while behind | 40,012 | 30,008 |
| Launch to desktop range ms | 849–1,085 | 967–1,151 |
| Launch to index range ms | 1,463–2,855 | 1,720–2,968 |

In an earlier sequential pair with the same index code the control
spent 4,530 ms of worker CPU and the candidate spent 5,420 ms. That
control copied 50,012 rows with no census. The candidate copied 30,011
rows and ran two censuses. Copy counts alone do not measure total work.
There is no consistent launch latency win in these small samples.

The overlap trial added a source while each of three directory markers
was pending. All three required a census. The last independent addition
and removal reached the exact expected roster in 2.50 and 2.35 s.
Every observed current witness matched the expected set. The test
cannot detect an intermediate state between samples.
