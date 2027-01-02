# Activity previews during catalog loading

The Activity source carries the full row ID, including the computer.
Resolving a file or preview used to search the ordered session array.
Reading that array also subscribed each preview to every membership
change. With an active session near the end of a large catalog, an
unrelated page could cause many full scans before the next frame.

The client now reads the catalog row by ID. The reactive row keeps its
folder and machine fields live. A missing target has no file scope.
The regression in `activity-position.render.test.ts` covers two computers
with the same native key, a folder change, removal and return. It also
switches the source of a tool result. Use the existing client test runner
to repeat it without a desktop window.

## Reproduction

Use the [project filter entry](../../client/bench/README.md) with
`VITE_BENCH_PREVIEWS=1` on the build command. For the control keep the
same fixture and use `client/src/ui/sessions/Activity.tsx` from
`7ceb83c60`. Alternate builds in separate WebKitGTK processes. Load
50,000 rows, show four synthetic replies with local image links for
the last session, then append 12 pages of 256 rows each. The list and
Activity share the same reactive store. Each run must keep the original
tiles and reach 53,072 rows. The timer excludes fixture preparation,
the next frame, disk access, native IPC and file downloads.

In a separate diagnostic comparison, a counter replaced the preview
subscription at the store boundary. Both control windows registered
four initial subscriptions and 48 cancellations followed by 48 new
subscriptions. Both fixed windows registered just the initial four.
All windows retained the tile elements. A repeated subscription does
not imply a network transfer. The media store can satisfy it from cache.
Compilers were active throughout this comparison.

## Isolated Mac comparison

The Mac display was locked. A temporary variant of the render regression
used Vitest and happy-dom with its existing deterministic virtualizer.
It loaded 49,998 filler rows and the same key on two computers with the
target last. After mounting four previews it applied twelve more pages
of 256 rows each. Only the synchronous catalog call was timed, using
`vi.getRealSystemTime()` because the test controls the other clocks.
The preview service was a subscription counter.

| Version in run order | Median ms per page | Restarts | Mean host CPU |
| --- | ---: | ---: | ---: |
| Fixed | 28.5 | 0 | 15.41% |
| Original | 1641 | 48 | 16.03% |
| Original | 1636 | 48 | 16.90% |
| Fixed | 26.5 | 0 | 17.27% |

All four processes reached 53,072 rows. The host monitor excluded
the benchmark's own Vitest process from compiler detection. It found
no competing builds and peak host CPU stayed below 29%. These
measurements cover reactive work in the test runtime. A native window
also performs layout, painting and IPC.

## Launch batch experiment

The [launch fixture](2027-01-01-first-launch.md) also ran eight windows
with the same service and alternating release probes. A trial limit on
background rows cut the launch batch from 256 rows to 67, 68 and 70 in
three of the four candidate windows. Their catalog writes took 2–3 ms.
Whole synchronous application still took 77, 58 and 56 ms respectively.
The fourth candidate delivered 256 rows in 45 ms. The controls took
63, 57, 52 and 55 ms. No build was detected, but only two windows passed
the host load guard. This gave no reliable improvement in selection time.
The native delivery policy stays unchanged.

The launch report now records `batch_rows` and `batch_ms` when the
observed row was part of the current application. It completes the
measurement after synchronous effects finish. This lets a future run
separate store application and detail mounting from the wait for the
first visible badge.
