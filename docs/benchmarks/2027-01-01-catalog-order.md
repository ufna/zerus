# Publishing the session order while a launch is visible

The [launch delivery comparison](2026-12-31-window-arrival.md) changed
when the new row reached the window. It also changed the number of
renderer batches before completion. To compare the same work, use the
[fixed page benchmark](../../client/bench/README.md#session-catalog-pages)
with both versions of the store, alternating the order of the builds.
The reference for this run was the catalog from 3e19a83c0.

The first 256 saved rows establish the viewport. The remaining 49,744
arrive in 195 batches, one per animation callback. A new session in a
second project is selected after 10,496 saved rows in the early case
and after all 50,000 in the late case. The launch, initial render and
final rank verification are outside the synchronous append samples.
Each early run requires 155 successful center hits during the hold and
one after releasing the temporary neighbours, with no change in badge
position. Both cases check all 50,001 card identities in final order.

## Cost of publishing string keys

Assigning the concatenated order through Solid's store producer calls
`unwrap` on each key, including every earlier page. A signal now
publishes the new array through a getter on the same store. Consumers
still read a protected array and can retain an earlier snapshot.
Status-only changes leave the order alone. The key array still gets
copied, so total copying grows faster than linearly for fixed pages.

For an isolated check, append strings of the same length in pages of 256
with one computed reader of the unwrapped order. Verify the last key on
every notification and the complete sequence at the end. Use the same
concatenation in both cases. In the control assign the array through
`setStore(produce(...))`. In the candidate pass it to the signal setter.
The table gives median milliseconds after one warmup per version, four
trials each, in ABBA BAAB order. The work column counts key visits in
the control's recursive unwrap alone.

| Keys | Visits | V8 control | V8 signal | JavaScriptCore control | JavaScriptCore signal |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | 209,680 | 9.05 | 0.85 | 23 | 1.5 |
| 50,000 | 4,942,160 | 206.2 | 16.85 | 540.5 | 17.5 |
| 100,000 | 19,618,720 | 824.75 | 71.55 | 2,153 | 72 |

Both Mac processes passed the [load guard](2026-12-31-window-load.md).
V8 used Node with browser conditions. JavaScriptCore used a JSContext
with the browser build of Solid. The test excludes session objects,
rendering and native delivery. Its timings cannot predict window latency.

## Mounted WebKitGTK check

In an exploratory eight-window run on Arch under Xvfb, the client applied
the same pages with both selection timings. There were no detected builds.
One early control exceeded the CPU guard. Both late pairs qualified.
Synchronous appends took 2,773 and 2,538 ms on the reference, 2,353 and
2,154 ms on the candidate. The one qualified early pair took 2,962 and
2,900 ms respectively. The first qualified early pair in a separate
repeat went the other way at 2,739 and 2,835 ms. Frame waits and badge
checks were outside these sums.

The isolated key traversal is reproducible. These small window samples
do not establish a speedup for an early reveal. Keep selection timing
fixed when comparing future changes. In particular, retain the same
viewport, batch sizes and checks of previously mounted neighbours.
