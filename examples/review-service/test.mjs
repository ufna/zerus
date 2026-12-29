import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, observe, wake, receipt, act, follow] = [0, 1, 2, 3, 4, 5];
const outcomes = [[1, "Accepted"], [2, "Refused"], [3, "Unknown"]];
const statuses = [[1, "Idle"], [2, "Busy"], [3, "Offline"]];
const launch = { id: 1, label: "Prepare session" };
const message = { id: 2, label: "Prepare message" };

// Each snapshot must work with a fresh instance, including after a cursor gap.
let cursor = 0;
function step({ state }, event, value = 0, capacity = 8192) {
  const { memory, zerus_step_v1 } = new WebAssembly.Instance(module).exports;
  const bytes = Buffer.from(memory.buffer);
  const input = 98304, output = 114688;
  if (event === observe || event === follow) cursor += 2;
  [state.length, event, value, cursor].forEach((n, i) => bytes.writeUInt32LE(n, input + 4 * i));
  bytes.write(state, input + 16, "ascii");
  const count = zerus_step_v1(input, 16 + state.length, output, capacity);
  if (!count) return null;
  assert.ok(count > 0 && count <= capacity);
  const view = JSON.parse(bytes.toString("utf8", output, output + count));
  assert.match(view.state, /^[0-9a-f]{4}$/);
  assert.equal(view.wakeMs, null);
  assert.equal(view.page.title, "Code review");
  assert.deepEqual(view.tab, { ...view.page, actions: [] });
  if (event !== act) assert.equal(view.intent, null);
  return view;
}

function passive(view) {
  assert.deepEqual(view.page.actions, []);
  for (const id of [1, 2]) assert.equal(step(view, act, id), null);
  assert.equal(step(view, wake).state, view.state);
}

const first = step({ state: "" }, init);
passive(first);
assert.equal(step(first, follow, 1), null);
for (const state of ["", "0000", "1200", "1040", "1005", "ffff"])
  assert.equal(step({ state }, observe, 1), null);

for (const [status] of statuses.slice(1)) passive(step(first, observe, status));
const source = step(first, observe, 1);
assert.deepEqual(source.page.actions, [launch]);
assert.equal(step(source, follow, 1), null);
assert.equal(step(source, act, 2), null);
const opening = step(source, act, 1);
assert.deepEqual(opening.intent, {
  kind: "start", text: "Open a blank Codex session for code review.",
});
assert.equal(step(opening, follow, 1), null);
for (const [code] of outcomes.slice(1)) {
  const finished = step(opening, receipt, code);
  passive(step(finished, observe, 1));
  assert.equal(step(finished, follow, 1), null);
}

const created = step(opening, receipt, 1);
passive(created);
for (const [status] of statuses) passive(step(created, observe, status));
for (const status of [0, 4]) assert.equal(step(created, follow, status), null);
const busy = step(created, follow, 2);
passive(busy);
const offline = step(busy, follow, 3);
passive(offline);
const child = step(offline, follow, 1);
assert.deepEqual(child.page.actions, [message]);
assert.equal(step(child, act, 1), null);
assert.equal(step(child, observe, 1), null);
assert.equal(step(child, act, 2, 8), null);
const sending = step(child, act, 2);
assert.deepEqual(sending.intent, {
  kind: "send", text: "Review the latest commit for regressions and report your findings here.",
});
for (const pending of [opening, sending]) {
  passive(pending);
  assert.equal(pending.tab.rows[1].value, "Awaiting review");
  for (const code of [0, 4]) assert.equal(step(pending, receipt, code), null);
}

for (const [code, outcome] of outcomes) {
  let done = step(sending, receipt, code);
  passive(done);
  assert.equal(step(done, receipt, code), null);
  assert.equal(step(done, observe, 1), null);
  for (const [status, description] of [...statuses, statuses[0]]) {
    done = step(done, follow, status);
    passive(done);
    assert.deepEqual(done.page.rows, [
      { label: "Created session", value: description },
      { label: "Message", value: outcome },
    ]);
  }
}
console.log("Code review guest checks passed.");
