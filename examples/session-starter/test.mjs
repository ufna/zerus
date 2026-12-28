import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
assert.deepEqual(WebAssembly.Module.exports(module).map(({ name }) => name).sort(),
  ["memory", "zerus_step_v1"]);

const [init, observe, wake, receipt, act, follow] = [0, 1, 2, 3, 4, 5];
function step({ state }, event, value = 0, capacity = 8192) {
  const { memory, zerus_step_v1 } = new WebAssembly.Instance(module).exports;
  const bytes = Buffer.from(memory.buffer);
  const input = 98304, output = 114688;
  [state.length, event, value, 7].forEach((n, i) => bytes.writeUInt32LE(n, input + 4 * i));
  bytes.write(state, input + 16, "ascii");
  const count = zerus_step_v1(input, 16 + state.length, output, capacity);
  if (!count) return null;
  assert.ok(count > 0 && count <= capacity);
  const view = JSON.parse(bytes.toString("utf8", output, output + count));
  assert.equal(view.wakeMs, null);
  assert.deepEqual(view.tab.actions, []);
  if (event !== act) assert.equal(view.intent, null);
  return view;
}

const first = step({ state: "" }, init);
const idle = step(first, observe, 1);
assert.deepEqual(idle.page.actions, [{ id: 1, label: "Prepare session" }]);
assert.equal(step(idle, act, 2), null);
assert.equal(step(idle, receipt, 1), null);
assert.equal(step(idle, act, 1, 8), null);
assert.equal(step({ state: "ff" }, act, 1), null);
const pending = step(idle, act, 1);
assert.deepEqual(pending.intent, {
  kind: "start", text: "Open a blank Codex session for a second opinion.",
});
assert.equal(step(pending, receipt, 0), null);
assert.equal(step(pending, receipt, 4), null);
assert.equal(step(pending, init), null);
for (const held of [first, step(idle, observe, 2), step(idle, observe, 3), pending]) {
  assert.deepEqual(held.page.actions, []);
  assert.equal(step(held, act, 1), null);
  assert.equal(step(held, follow, 1), null);
  assert.equal(step(held, wake).state, held.state);
}
for (const [result, description] of [[1, "Accepted"], [2, "Refused"], [3, "Unknown"]]) {
  const done = step(pending, receipt, result);
  assert.equal(done.tab.rows[0].value, description);
  assert.equal(step(done, receipt, result), null);
  assert.equal(step(done, act, 1), null);
  const fresh = step(step(done, observe, 1), wake);
  if (result !== 1) assert.equal(step(fresh, follow, 1), null);
  if (result === 2) {
    assert.deepEqual(fresh.page.actions, idle.page.actions);
    assert.deepEqual(step(fresh, act, 1), pending);
  } else {
    assert.deepEqual(fresh.page.actions, []);
    assert.equal(step(fresh, act, 1), null);
  }
}
const accepted = step(pending, receipt, 1);
assert.equal(step(accepted, follow, 0), null);
assert.equal(step(accepted, follow, 4), null);
assert.equal(step(accepted, observe, 1).page.rows[0].label, "Selected session");
let following = accepted;
for (const [status, description] of [[1, "Idle"], [2, "Busy"], [3, "Offline"], [1, "Idle"]]) {
  following = step(following, follow, status);
  assert.match(following.state, /^[0-9a-f]{2}$/);
  for (const surface of [following.page, following.tab]) {
    assert.deepEqual(surface.actions, []);
    assert.deepEqual(Object.fromEntries(surface.rows.map(row => [row.label, row.value])), {
      "Created session": description, "Read-only": "Following",
    });
  }
  assert.equal(step(following, act, 1), null);
  assert.equal(step(following, receipt, 2), null);
  assert.equal(step(following, observe, 1), null);
  assert.deepEqual(step(following, wake), following);
}
console.log("Session Starter guest checks passed.");
