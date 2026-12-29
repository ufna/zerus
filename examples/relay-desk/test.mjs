import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, receipt, act, snapshot] = [0, 3, 4, 7];
const statuses = ["Waiting", "Idle", "Busy", "Offline"];
const accept = [{ id: 1, label: "Accept handoff" }];
const decide = [{ id: 2, label: "Pass review" }, { id: 3, label: "Request changes" }];
const send = {
  kind: "send", text: "Review the handoff in the latest commit and report any required changes here.",
};

// Each event gets a fresh worker. Simulate missed observations between samples.
let cursor = 0;
function step({ state }, event, value = 0, tail = [], capacity = 8192) {
  const { memory, zerus_step_v1 } = new WebAssembly.Instance(module).exports;
  const bytes = Buffer.from(memory.buffer);
  const input = 98304, output = 114688;
  if (event === snapshot) cursor += 2;
  [state.length, event, value, cursor].forEach((n, i) => bytes.writeUInt32LE(n, input + 4 * i));
  bytes.write(state, input + 16, "ascii");
  bytes.set(tail, input + 16 + state.length);
  bytes[output + capacity] = 123;
  const count = zerus_step_v1(input, 16 + state.length + tail.length, output, capacity);
  assert.equal(bytes[output + capacity], 123);
  if (!count) return null;
  assert.ok(count > 0 && count <= capacity);
  const view = JSON.parse(bytes.toString("utf8", output, output + count));
  assert.match(view.state, /^1[0-3]{2}[0-4]{2}[0-2]$/);
  assert.equal(view.wakeMs, null);
  assert.equal(view.page.title, "Relay desk");
  assert.deepEqual(view.tab, { ...view.page, actions: [] });
  assert.deepEqual(view.intent, event === act && value === 1 ? send : null);
  return view;
}

function assertView(view, reviewer, producer, attempts, decision, actions) {
  assert.deepEqual(view.page.rows, [
    { label: "Reviewer", value: statuses[reviewer] },
    { label: "Producer", value: statuses[producer] },
    { label: "Handoff", value: attempts.length ? "Accepted" : "Waiting" },
    { label: "Attempt 1", value: attempts[0] ?? "None" },
    { label: "Attempt 2", value: attempts[1] ?? "None" },
    { label: "Decision", value: decision },
  ]);
  assert.deepEqual(view.page.actions, actions);
  for (const id of [1, 2, 3, 4]) {
    if (!actions.some(a => a.id === id)) assert.equal(step(view, act, id), null);
  }
}

function sampleAll(view, attempts, decision, whenIdle) {
  for (const reviewer of [3, 2, 1]) {
    for (const producer of [3, 2, 1]) {
      view = step(view, snapshot, 2, [reviewer, producer]);
      assertView(view, reviewer, producer, attempts, decision,
        reviewer === 1 && producer === 1 ? whenIdle : []);
    }
  }
  return view;
}

const initial = step({ state: "" }, init);
assertView(initial, 0, 0, [], "Waiting", []);
const ready = sampleAll(initial, [], "Waiting", accept);
assert.equal(step(ready, act, 1, [], 12), null);
assert.equal(step(ready, act, 1, [1]), null);
assert.equal(step(ready, receipt, 1), null);
for (const state of ["", "10000", "1000000", "011000", "1a1000", "110000", "111010", "111211", "111301"])
  assert.equal(step({ state }, snapshot, 2, [1, 1]), null);
for (const tail of [[1], [1, 1, 1], [1, 0], [0, 1], [4, 1], [1, 255]])
  assert.equal(step(ready, snapshot, 2, tail), null);
for (const n of [1, 3, 4]) {
  assert.equal(step(ready, snapshot, n, [1, 1]), null);
  assert.equal(step(ready, snapshot, n, Array(n).fill(1)), null);
}
for (const event of [init, 1, 2, 5, 6, 8]) assert.equal(step(ready, event, 1), null);

function attempt(view, previous) {
  const offered = step(view, act, 1);
  assertView(offered, 1, 1, [...previous, "Awaiting review"], "Waiting", []);
  const pending = sampleAll(offered, [...previous, "Awaiting review"], "Waiting", []);
  for (const bad of [0, 4]) assert.equal(step(pending, receipt, bad), null);
  for (const [code, outcome] of [[1, "Submitted"], [2, "Refused"], [3, "Unknown"]]) {
    const attempts = [...previous, outcome];
    const settled = step(pending, receipt, code);
    assertView(settled, 0, 0, attempts, "Waiting", []);
    assert.equal(step(settled, receipt, code), null);
    const retry = outcome === "Refused" && !previous.length;
    const idle = sampleAll(settled, attempts, "Waiting", outcome === "Submitted" ? decide : retry ? accept : []);
    if (retry) attempt(idle, attempts);
    if (outcome === "Submitted") {
      for (const [action, result] of [[2, "Passed"], [3, "Changes requested"]]) {
        const final = step(idle, act, action);
        assertView(final, 1, 1, attempts, result, []);
        sampleAll(final, attempts, result, []);
      }
    }
  }
}

attempt(ready, []);
console.log("Relay desk guest checks passed.");
