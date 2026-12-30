# A launch while the window loads, 2026-12-30

The [first selection measurements](2026-12-30-window-selection.md)
separated the arrival of the new key from a probe that waited for every
saved row before selecting it. The new `arrival` mode sends the launch
as soon as the window starts and uses the existing name index to select
and reveal the session once, as soon as its key arrives.

On Arch with 10,000 saved sessions, the initial three controls recorded
the service write at 356–553 ms and the key in the window at 3.26–3.75 s.
CPU PSI some was 35–43% with concurrent builds. There was still a queue
even after removing the full roster requirement for selection.

## What changed

After the native walk and revision checks, the renderer can still have
thousands of ordinary rows waiting for delivery. Each window pull keeps
up to 48 viewport requests first, then up to 32 journal keys, each at most
2 KiB including the computer ID. Even a minimum 128-row page has room
for at least 48 ordinary rows. Each hint refers to the current pending
value and expires at the next pull. Removals and other atomic changes
keep their existing barriers. The native walk still reads through the
baseline before replaying its journal. The change does not advance a
cursor or expose unverified rows.

In an early trial the selected badge was visible at 6,016 rows and
offscreen at completion. A page can fill a gap between the top visible
neighbour and the explicitly revealed session. The list now preserves
the revealed card's position across compatible inserts while it is fully
visible. Scrolling away, changing selection or filters, or moving the row
to a distant rank restores ordinary anchoring.

A separate mounted WebKitGTK check revealed the last of 501 cards in
a 701 px viewport. Inserting a single 94 px card immediately above the
target moved its top from 607 to 701 px before the change. With the fix
it stayed at 607 px after inserting 1, 128 and 1,000 cards in sequence.
After a manual 17 px scroll, another insert left the scroll offset alone.

## End-to-end check

Use the [launch fixture](2026-12-29-session-start.md) with two release
clients built with the same arrival probe. On Linux prepend
`xvfb-run -a -s '-screen 0 1600x1080x24'`. Use a visible desktop on Mac.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --gui "$gui" \
  --control-gui "$control" --window-state arrival --saved 10000 \
  --rounds 8 --settle 2 --stages --isolated-presence
```

The driver alternates fresh windows in ABBA BAAB order on one warm
service. It launches a scripted agent through the real CLI. Each proof
requires two consecutive animation callbacks with the selected matching
badge fully inside the viewport and passing a center hit test. The first
callback of the pair gives `frame`. The client repeats the proof at the
complete roster without a second selection or reveal (`full_frame`).
When the first proof already has all rows, it counts for both. The
fixture excludes the creation dialog and physical display scanout.
