import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, receipt, act, snapshot, reply, changed] = [0, 3, 4, 7, 8, 9];
const statuses = ["Waiting", "Idle", "Busy", "Offline"];
const initial = "Not requested", pending = "Awaiting confirmation", stale = "Changed";
const reference = process.argv[3] === "--reference";
const changes = "Changes requested", unsupported = "Unsupported reply";
const approved = reference ? "Approved for reference" : "Approved for sent copy";
const labels = ["Request review", "Request changes", "Request another review"];
const review = reference
  ? "Review the referenced Git tree change from base to commit in your authorized local repository. Verify the reference digest and inspect the objects. Use code 1 only after review or 2 for changes or unavailable objects."
  : "Review only the included text. Use code 1 to approve this copy or 2 to request changes.";
const revise = `Revise the ${reference ? "Git change" : "text"} using the feedback I shared. Use code 1 when ready or 2 if blocked.`;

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
  assert.match(view.state, /^02[0-3]{2}[0-2][0-8]$/);
  assert.equal(view.wakeMs, null);
  assert.equal(view.page.title, "Revision desk");
  assert.deepEqual(view.tab, { ...view.page, actions: [] });
  if (event !== act) assert.equal(view.intent, null);
  return view;
}

function check(view, pair, stages, action) {
  assert.deepEqual(view.page.rows, [
    { label: "Reviewer", value: statuses[pair[0]] },
    { label: "Producer", value: statuses[pair[1]] },
    { label: "First review", value: stages[0] },
    { label: "Revision", value: stages[1] },
    { label: "Second review", value: stages[2] },
  ]);
  assert.deepEqual(view.page.actions, action ? [{ id: action, label: labels[action - 1] }] : []);
  for (const id of [0, 1, 2, 3, 4]) {
    if (id !== action) assert.equal(step(view, act, id), null);
  }
  if (!stages.includes(pending)) assert.equal(step(view, receipt, 1), null);
  if (!stages.includes("Awaiting result") && !stages.includes("Awaiting reply"))
    assert.equal(step(view, reply, 1), null);
  if (!stages.includes("Awaiting result")) assert.equal(step(view, changed), null);
}

function sampleAll(view, stages, whenIdle) {
  for (const reviewer of [3, 2, 1]) {
    for (const producer of [3, 2, 1]) {
      const pair = [reviewer, producer];
      view = step(view, snapshot, 2, pair);
      check(view, pair, stages, reviewer === 1 && producer === 1 ? whenIdle : undefined);
    }
  }
  return view;
}

const fresh = step({ state: "" }, init);
const start = [initial, initial, initial];
check(fresh, [0, 0], start);
const ready = sampleAll(fresh, start, 1);
for (const state of ["", "02000", "0200000", "121100", "029100", "021000", "021130", "021104", "021113",
                     "021118", "021129", "011103", "011123"])
  assert.equal(step({ state }, snapshot, 2, [1, 1]), null);
for (const pair of [[1], [1, 1, 1], [1, 0], [0, 1], [4, 1], [1, 255]])
  assert.equal(step(ready, snapshot, 2, pair), null);
for (const n of [1, 3, 4]) assert.equal(step(ready, snapshot, n, [1, 1]), null);
for (const event of [init, 1, 2, 5, 6, 10]) assert.equal(step(ready, event, 1), null);

function round(ready, index) {
  const producer = index === 1;
  const submitted = producer ? "Awaiting reply" : "Awaiting result";
  const stages = status => [
    index === 0 ? status : changes,
    producer ? status : index === 0 ? initial : "Ready",
    index === 2 ? status : initial,
  ];
  const id = index + 1;
  assert.equal(step(ready, act, id, [], 12), null);
  assert.equal(step(ready, act, id, [1]), null);
  const proposal = step(ready, act, id);
  check(proposal, [1, 1], stages(pending));
  assert.deepEqual(proposal.intent, producer
    ? { kind: "send", recipient: "secondary", text: revise }
    : { kind: "send", recipient: "primary", text: review, compare: 1 });
  sampleAll(proposal, stages(pending));
  for (const code of [0, 4]) assert.equal(step(proposal, receipt, code), null);
  for (const [result, label] of [[2, "Refused"], [3, "Unknown"]]) {
    const closed = step(proposal, receipt, result);
    check(closed, [0, 0], stages(label));
    sampleAll(closed, stages(label));
  }

  const sent = step(proposal, receipt, 1);
  check(sent, [0, 0], stages(submitted));
  const idle = sampleAll(sent, stages(submitted));
  const busy = step(sent, snapshot, 2, [2, 3]);
  for (const code of [0, 65536, 0xffffffff]) assert.equal(step(sent, reply, code), null);
  assert.equal(step(sent, reply, 1, [1]), null);
  assert.equal(step(sent, changed, 1), null);
  assert.equal(step(sent, changed, 0, [1]), null);
  if (!producer) {
    const different = step(sent, changed);
    check(different, [0, 0], stages(stale));
    for (const sample of [idle, busy]) assert.deepEqual(step(sample, changed), different);
    const retry = sampleAll(different, stages(stale), id);
    assert.deepEqual(step(retry, act, id), proposal);
  }
  const answers = producer ? ["Ready", "Blocked"] : [approved, changes];
  for (const [code, label] of [[1, answers[0]], [2, answers[1]], [3, unsupported], [65535, unsupported]]) {
    const answered = step(sent, reply, code);
    check(answered, [0, 0], stages(label));
    for (const sample of [idle, busy]) assert.deepEqual(step(sample, reply, code), answered);
    assert.equal(step(answered, reply, code), null);
    const next = index === 0 && code === 2 || producer && code === 1;
    const refreshed = sampleAll(answered, stages(label), next ? id + 1 : undefined);
    if (next) round(refreshed, index + 1);
  }
}

round(ready, 0);
console.log("Revision desk guest checks passed.");
