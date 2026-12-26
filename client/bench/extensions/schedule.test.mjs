import assert from "node:assert/strict";
import { test } from "node:test";
import { balancedSchedule, overlaps } from "./schedule.ts";

test("each full half uses 72 distinct offset bins and a bounded cadence", () => {
  const orders = new Set();
  for (const pair of [1, 2, 3]) {
    for (const typing of [false, true]) {
      const due = balancedSchedule(20, pair, typing);
      assert.deepEqual(due, balancedSchedule(20, pair, typing));
      assert.equal(due.length, 72);
      const bins = due.map(ms => Math.floor(ms % 200 / 200 * 72));
      orders.add(bins.join(","));
      assert.deepEqual(bins.sort((a, b) => a - b), Array.from({ length: 72 }, (_, i) => i));
      assert.ok(due[0] >= 200 && due.at(-1) <= 9800);
      for (let i = 1; i < due.length; i++) {
        assert.ok(due[i] - due[i - 1] > 66);
        assert.ok(due[i] - due[i - 1] < 234);
      }
    }
  }
  assert.equal(orders.size, 6);
});

test("queued inputs and pre-frame applications are independent, with no discarded events", () => {
  const inputs = [
    [5, 5, 12, 14], [10, 15, 21, 22], [15, 16, 20, 23], [25, 30, 42, 43],
  ];
  const batches = [[9, 10, 15, 0, 0], [19, 20, 30, 0, 0]];
  assert.deepEqual(overlaps(inputs, batches), { inputs: 4, dueDuringApply: 2, applyBeforeFrame: 2 });
});
