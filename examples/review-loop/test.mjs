import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, receipt, act, snapshot, reply] = [0, 3, 4, 7, 8];
const statuses = ["Waiting", "Idle", "Busy", "Offline"];
const initial = "Not requested", pending = "Awaiting confirmation", submitted = "Awaiting reply";
const changes = "Changes requested", approved = "Approved", unsupported = "Unsupported reply";
const request = "Request review", again = "Request another review";

// Each event runs in a new worker. Only the serialized state survives.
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
  assert.match(view.state, /^01[0-3]{2}[0-7]{2}$/);
  assert.equal(view.wakeMs, null);
  assert.equal(view.page.title, "Review loop");
  assert.deepEqual(view.tab, { ...view.page, actions: [] });
  if (event !== act) assert.equal(view.intent, null);
  return view;
}

function check(view, pair, reviews, action) {
  assert.deepEqual(view.page.rows, [
    { label: "Reviewer", value: statuses[pair[0]] },
    { label: "Producer", value: statuses[pair[1]] },
    { label: "First review", value: reviews[0] },
    { label: "Second review", value: reviews[1] },
  ]);
  assert.deepEqual(view.page.actions, action ? [{ id: 1, label: action }] : []);
  for (const id of [0, 1, 2, 3]) {
    if (id !== 1 || !action) assert.equal(step(view, act, id), null);
  }
  if (!reviews.includes(pending)) assert.equal(step(view, receipt, 1), null);
  if (!reviews.includes(submitted)) assert.equal(step(view, reply, 1), null);
}

function sampleAll(view, reviews, whenIdle) {
  for (const reviewer of [3, 2, 1]) {
    for (const producer of [3, 2, 1]) {
      const pair = [reviewer, producer];
      view = step(view, snapshot, 2, pair);
      check(view, pair, reviews, reviewer === 1 && producer === 1 ? whenIdle : undefined);
    }
  }
  return view;
}

const fresh = step({ state: "" }, init);
check(fresh, [0, 0], [initial, initial]);
const ready = sampleAll(fresh, [initial, initial], request);
for (const state of ["", "01000", "0100000", "111100", "019100", "011000", "011180", "011101", "011148"])
  assert.equal(step({ state }, snapshot, 2, [1, 1]), null);
for (const pair of [[1], [1, 1, 1], [1, 0], [0, 1], [4, 1], [1, 255]])
  assert.equal(step(ready, snapshot, 2, pair), null);
for (const n of [1, 3, 4]) assert.equal(step(ready, snapshot, n, [1, 1]), null);
for (const event of [init, 1, 2, 5, 6, 9]) assert.equal(step(ready, event, 1), null);
assert.equal(step(ready, act, 1, [], 12), null);
assert.equal(step(ready, act, 1, [1]), null);

function round(ready, second) {
  const reviews = status => second ? [changes, status] : [status, initial];
  const proposal = step(ready, act, 1);
  check(proposal, [1, 1], reviews(pending));
  assert.deepEqual(proposal.intent, {
    kind: "send", text: second
      ? "Review the revised commit. Use code 1 to approve or 2 to request changes."
      : "Review the latest commit. Use code 1 to approve or 2 to request changes.",
  });
  sampleAll(proposal, reviews(pending));
  for (const code of [0, 4]) assert.equal(step(proposal, receipt, code), null);
  for (const [result, label] of [[2, "Refused"], [3, "Unknown"]]) {
    const closed = step(proposal, receipt, result);
    check(closed, [0, 0], reviews(label));
    sampleAll(closed, reviews(label));
  }

  const sent = step(proposal, receipt, 1);
  check(sent, [0, 0], reviews(submitted));
  const idle = sampleAll(sent, reviews(submitted));
  const busy = step(sent, snapshot, 2, [2, 3]);
  for (const code of [0, 65536, 0xffffffff]) assert.equal(step(sent, reply, code), null);
  assert.equal(step(sent, reply, 1, [1]), null);
  for (const [code, label] of [[1, approved], [2, changes], [3, unsupported], [65535, unsupported]]) {
    // Reply before any sample, during work or after completion.
    const answered = step(sent, reply, code);
    check(answered, [0, 0], reviews(label));
    for (const sample of [idle, busy]) assert.deepEqual(step(sample, reply, code), answered);
    assert.equal(step(answered, reply, code), null);
    const next = !second && code === 2;
    const refreshed = sampleAll(answered, reviews(label), next ? again : undefined);
    if (next) round(refreshed, true);
  }
}

round(ready, false);
console.log("Review loop guest checks passed.");
