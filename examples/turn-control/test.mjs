import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, observe, wake, receipt, act, interruptible] = [0, 1, 2, 3, 4, 6];
const outcomes = [[1, "Submitted"], [2, "Refused"], [3, "Unknown"]];
const statuses = [[1, "Idle"], [2, "Busy"], [3, "Offline"]];
const prepare = { id: 1, label: "Prepare interruption" };

// Each snapshot must work with a fresh instance, including after a cursor gap.
let cursor = 0;
function step({ state }, event, value = 0, capacity = 8192) {
  const { memory, zerus_step_v1 } = new WebAssembly.Instance(module).exports;
  const bytes = Buffer.from(memory.buffer);
  const input = 98304, output = 114688;
  if (event === observe || event === interruptible) cursor += 2;
  [state.length, event, value, cursor].forEach((n, i) => bytes.writeUInt32LE(n, input + 4 * i));
  bytes.write(state, input + 16, "ascii");
  const count = zerus_step_v1(input, 16 + state.length, output, capacity);
  if (!count) return null;
  assert.ok(count > 0 && count <= capacity);
  const view = JSON.parse(bytes.toString("utf8", output, output + count));
  assert.match(view.state, /^[0-9a-f]{4}$/);
  assert.equal(view.wakeMs, null);
  assert.equal(view.page.title, "Turn control");
  assert.deepEqual(view.tab, { ...view.page, actions: [] });
  if (event !== act) assert.equal(view.intent, null);
  return view;
}

function passive(view) {
  assert.deepEqual(view.page.actions, []);
  for (const id of [1, 2]) assert.equal(step(view, act, id), null);
  assert.equal(step(view, wake).state, view.state);
}

const first = step({state: ""}, init);
passive(first);
for (const state of ["", "0000", "1200", "1040", "1005", "1124", "ffff"])
  assert.equal(step({ state }, observe, 1), null);
for (const [status] of statuses) passive(step(first, observe, status));
for (const status of [0, 1, 3, 4]) assert.equal(step(first, interruptible, status), null);
assert.equal(step(first, 5, 2), null);
const ready = step(first, interruptible, 2);
assert.deepEqual(ready.page.actions, [prepare]);
assert.equal(step(ready, act, 2), null);
assert.equal(step(ready, act, 1, 4), null);
passive(step(ready, observe, 2));
const pending = step(ready, act, 1);
assert.deepEqual(pending.intent, {
  kind: "interrupt", text: "Interrupt the current turn to revise the request.",
});
passive(pending);
assert.equal(pending.page.rows[1].value, "Awaiting review");
assert.equal(step(pending, receipt, 4), null);
for (const [code, outcome] of outcomes) {
  let done = step(pending, receipt, code);
  passive(done);
  assert.equal(step(done, receipt, code), null);
  for (const [status, description] of [...statuses, statuses[1]]) {
    done = step(done, observe, status);
    passive(done);
    assert.deepEqual(done.page.rows, [
      { label: "Session", value: description },
      { label: "Interruption", value: outcome },
    ]);
  }
  assert.deepEqual(step(done, interruptible, 2).page.actions, code === 3 ? [] : [prepare]);
}
console.log("Turn control guest checks passed.");
