import { expect, it } from "vitest";
import { frameLines } from "./liveFrame";

it("keeps complete launch reports inside the native perf_log character limit", () => {
  const n = Number.MAX_SAFE_INTEGER;
  const batch = { received: n, decoded: n, applying: n, rows: n, ms: n };
  const totals = { batches: n, rows: n, decodeMs: n, waitMs: n, applyMs: n, longestMs: n,
    long: n, loaded: false, headers: n };
  const arrival = { at: n, rows: n };
  const frame = { seq: n, status: "needs_attention", selected: false, applied: n, first: n, frame: n,
    rows: n, full: false, selectedAt: n, top: n, badgeY: n, height: n, mounted: n, below: n };
  const lines = frameLines({ ...frame, batch, arrival, totals });
  expect(lines.map(line => {
    expect(line.length).toBeLessThanOrEqual(500);
    return JSON.parse(line.slice("live-status ".length));
  })).toEqual([{ seq: n, frameDetails: { batch, arrival, totals } }, { ...frame, withDetails: true }]);
  expect(frameLines({ seq: 1, frame: 2, batch })).toEqual([
    "live-status " + JSON.stringify({ seq: 1, frame: 2, batch }),
  ]);
});
