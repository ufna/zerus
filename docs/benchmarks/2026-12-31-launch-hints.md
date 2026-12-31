# Launch delivery with an open catalog, 2026-12-31

## What waited

The detached launch creates its receipt before the first event under the
session ID. An indexed Watch pulse can already see that file while the
journal has nothing to suggest a new row. The next ordinary poll can be
250 ms away. The intervening replacement may still be reading a large
catalog when the event arrives.

Use the private detached launch fixture with a ready desktop service.
Run the same script with each CLI. This example uses 12 starts, alternating
ordinary starts and starts with a simulated presence write.

```sh
python3 -B scripts/bench/session-start.py --hgs "$CLI" --saved 10000 \
  --rounds 12 --settle 2 --isolated-presence --stages --quiet-host --journal-hint
```

The optional observer looks up the unique new session ID in the journal
index. It reads no event body. `hint`, `idle` and `index` are first observations
with a 5 ms sleep between checks. `watch` estimates service intake by
subtracting queue and write times from the recorded service completion.
The estimates include transport. A confirmed live launch can arrive before
the observer sees a matching certified idle row. A negative `watch - index`
measures that ordering. It says nothing about when the full index became
current. No window is involved.

## Scope of the change

The existing scan already counts files. An increase in the launch folder
can arm a check at 40, 80 and 120 ms during the usual 150 ms debounce.
A paced listing may leave a longer interval, capped by the next ordinary
pulse. Each check needs room for two 10 ms SQLite busy timeouts. This
reserves time for journal reads only. A successful lookup uses the existing
asynchronous live verifier, which can still be running when a listing falls
due. The count can also increase on an end receipt. Neither that count nor
a journal entry proves that any session should be shown.

The first candidate batch ends these checks. Busy reads fall back to the
ordinary poll. The stream retains its cursor, retry queue, launch identity
checks, limit of 20 early additions and mandatory listing. There is no
additional file enumeration or timer on a quiet catalog.

## Measurements

macOS, 10,000 saved sessions, 12 launches per version. Release builds
from `eb56922f0` with and without the Watch change. The candidate ran
first. Every startup and launch interval passed the
[host load guard](2026-12-31-window-load.md). Values are medians in ms
with observed ranges.

| Interval | Dev 6832 | Candidate |
| --- | ---: | ---: |
| Receipt to first session event | 224 (217–241) | 216 (207–235) |
| First session event to service intake | 233 (139–422) | 56 (37–259) |
| Certified idle observation to service intake | 130 (41–339) | −38 (−67–162) |
| Idle binding to idle row in desktop database | 232 (139–416) | 53 (31–257) |
| Launch dispatch to service write completion | 525 (415–699) | 327 (297–516) |

Eleven candidate launches arrived before the certified idle observation.
One still took 259 ms after the event. All 24 launches reached idle on
the original desktop generation. No launch disappeared or changed names
during verification. The worker reported no census or generation copy
during these launches. Separate runs can hit different phases of the
ordinary poll. These small samples establish neither a tail bound nor a
frame latency improvement.
