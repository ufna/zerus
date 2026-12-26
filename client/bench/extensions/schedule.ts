// One cycle of eight sender ticks, with 1 or 2 inputs per tick. The second
// coordinate selects one of twelve evenly spaced portions of a 200 ms tick.
// The order keeps adjacent inputs at least 66 ms apart, including the wrap.
const slots = [
  [0, 0], [0, 10], [1, 5], [2, 6], [3, 3], [3, 11],
  [4, 4], [5, 1], [5, 9], [6, 2], [6, 8], [7, 7],
] as const;
const jitter = [2, 5, 0, 3, 1, 4] as const;

/** Offsets in each ten-second half. The activation flag cannot affect them. */
export function balancedSchedule(seconds: 4 | 20, pair: number, typing: boolean): number[] {
  const cycles = seconds === 20 ? 6 : 1;
  const count = cycles * slots.length;
  return Array.from({ length: count }, (_, i) => {
    const cycle = Math.floor(i / slots.length);
    const [tick, portion] = slots[i % slots.length];
    // Visit every subdivision exactly once across six cycles. Rotate the
    // permutation between pairs and input modes, preserving the same bins.
    const shift = (cycle + portion + (pair - 1) * 2 + Number(typing)) % cycles;
    const bin = portion * cycles + (cycles === 1 ? 0 : jitter[shift]);
    return 200 * (1 + 8 * cycle + tick + (bin + 0.5) / count);
  });
}

export type BatchStamp = [arrival: number, start: number, end: number, sender: number, relay: number];
export type InputStamp = [due: number, dispatched: number, frame: number, nextTask: number];

export function overlaps(events: InputStamp[], batches: BatchStamp[]) {
  let dueDuringApply = 0, applyBeforeFrame = 0;
  for (const [due, dispatched, frame] of events) {
    if (batches.some(([, start, end]) => start <= due && due < end)) dueDuringApply++;
    if (batches.some(([, start]) => dispatched <= start && start < frame)) applyBeforeFrame++;
  }
  return { inputs: events.length, dueDuringApply, applyBeforeFrame };
}
