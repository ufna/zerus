# Session list extension comparison

This opt-in Linux benchmark uses the client's locked dependencies, WebKitGTK
4.1, GTK 3, PyGObject and Xvfb. Run from the repository root. Allow several
GiB for the browser. The runner prints JSON to stdout and removes its private
build, browser profile and report on exit. Use `agent-tmp run --` before the
command where available.

```sh
client/node_modules/.bin/tsc --project client/bench/extensions/tsconfig.json
bash client/bench/extensions/run.sh 3
```

Choose 1–5 pairs (default 3). The page mounts the production SessionList on
one synthetic catalog with 100 computers, 500 projects and 50,000 sessions.
Each pair compares the same Background package disabled and enabled, reversing
order on alternate pairs. Only the IPC boundary is simulated. The fixture
never launches the desktop app, an agent or a network peer.

Each mount warms up with 24 arrow keys. It then dispatches 48 synthetic
arrow keys in each of three states, with all computers live, 20 reconnecting,
then all restored. Every key must move selection to a visible, mounted row.
Background counts must follow 5,000 → 4,000 → 5,000. The extra view is
opened and cleared only after all the timed sequences.

- `trials` preserves each run. `pooled` summarizes individual samples per
  condition and state. Percentiles use nearest rank. Check sample counts
  and run-to-run variation before interpreting differences.
- `inputMs` measures from dispatch through the synchronous handler, the next
  animation callback and the following message task. These are synthetic
  browser timings. Xvfb cannot establish display or native input latency.
  `updateMs` times only the synchronous connection change.
- `idle` records a one-second window after settling. Any simulated command
  during this window fails the run. Each mount must issue one package read,
  hold one package subscription and release it on disposal. `setupCommands`
  includes the warm-up. Compare `viewportHeight` when the filter changes
  the number of visible rows. `inputAndConnectionCommands` excludes setup, the
  additional view check and cleanup. The browser's shared window
  visibility listener lasts for the page lifetime.

The runner's final process sample covers WebKit after the last unmount.
The command counters measure renderer requests only. No disk, network,
native service or whole-application performance can be inferred from them.
