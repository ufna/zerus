/** The native perf_log command keeps 500 characters including the prefix.
 * Send two complete JSON objects for launch frames, never a partial line. */
export function frameLines({ seq, batch, arrival, totals, ...frame }: {
  seq: number; batch?: object; arrival?: object; totals?: object; [key: string]: unknown;
}) {
  const line = (event: object) => "live-status " + JSON.stringify(event);
  return totals ? [
    line({ seq, frameDetails: { batch, arrival, totals } }),
    line({ seq, ...frame, withDetails: true }),
  ] : [line({ seq, ...frame, batch, arrival })];
}
