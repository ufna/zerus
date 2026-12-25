// @vitest-environment happy-dom
import { createRoot, createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import groups from "./examples/activity-groups.json";
import { packages, type InstalledPackage, type PackageManifest, type PackageSnapshot } from "./packages";
import type { RetainedSelection } from "./retainedActivity";
import { createRetainedJob } from "./retainedJobs";

const selected: RetainedSelection = {
  name: "codex/example", session_id: "session-a", run_id: "run-a", conversation_id: "conversation-a",
};
const digest = "a".repeat(64);
const installed: InstalledPackage = {
  manifest: groups as PackageManifest, enabled: true, source: "local", previous: null, digest,
};
const snapshot: PackageSnapshot = { revision: 3, packages: [installed] };
const base = { schema: 2, scope: "retained_activity" };
const idle = { ...base, status: "idle", token: "idle" };
const other = { ...base, status: "other", token: "b".repeat(64), active: true };
const running = {
  ...base, status: "running", token: "c".repeat(64), reason: null, package_digest: digest, pages: 16,
  rows: 2048, malformed: 1, oversized: 1, excluded: 2, partial: true,
  groups: { messages: 2000, tools: 42, errors: 1 }, ungrouped: 1,
};
const pausing = { ...running, status: "pausing" };
const paused = { ...running, status: "paused", reason: "budget", token: "d".repeat(64) };
const complete = { ...running, status: "complete", token: "e".repeat(64) };
const invalid = {
  ...running, status: "invalid", reason: "source_changed", pages: 0,
  rows: 0, malformed: 0, oversized: 0, excluded: 0, partial: false,
  groups: { messages: 0, tools: 0, errors: 0 }, ungrouped: 0,
};

function deferred() {
  let resolve!: (value: unknown) => void;
  const promise = new Promise(done => { resolve = done; });
  return { promise, resolve };
}

const cleanup: (() => void)[] = [];
afterEach(() => {
  cleanup.splice(0).forEach(dispose => dispose());
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function setup() {
  vi.useFakeTimers();
  const invoke = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const [selection, select] = createSignal<RetainedSelection | undefined>(selected);
  const [id, choose] = createSignal(groups.id);
  const [state, update] = createSignal<PackageSnapshot | undefined>(snapshot);
  vi.spyOn(packages, "snapshot").mockImplementation(state);
  vi.spyOn(packages, "saving").mockReturnValue(false);
  const use = vi.spyOn(packages, "use");
  return createRoot(dispose => {
    cleanup.push(dispose);
    const job = createRetainedJob(selection, id);
    return { job, invoke, use, select, choose, update, dispose };
  });
}

it("requires explicit inspection, uses the observed token once and replaces cumulative totals", async () => {
  const { job, invoke, use, select, update } = setup();
  await Promise.all([job.start(), job.resume(), job.pause()]);
  await vi.advanceTimersByTimeAsync(5000);
  expect(invoke).not.toHaveBeenCalled();
  expect(use).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce(idle).mockResolvedValueOnce(paused).mockResolvedValueOnce(complete);
  await Promise.all([job.inspect(), job.inspect()]);
  expect(job.value()).toEqual(idle);
  await vi.advanceTimersByTimeAsync(5000);
  expect(invoke).toHaveBeenCalledOnce();
  const start = job.start();
  expect(job.busy()).toBe(true);
  expect(job.working()).toBe(true);
  select({ ...selected });
  update({ ...snapshot });
  await Promise.all([start, job.start(), job.inspect()]);
  expect(job.value()).toEqual(paused);
  expect(job.busy()).toBe(false);
  await Promise.all([job.resume(), job.resume()]);
  expect(job.value()).toEqual(complete);
  expect(job.working()).toBe(false);
  await vi.advanceTimersByTimeAsync(5000);
  const source = { ...selected, revision: 3, id: groups.id, digest };
  expect(invoke.mock.calls.map(args => args.slice(0, 2))).toEqual([
    ["extension_activity_job", { request: { ...source, action: "inspect" } }],
    ["extension_activity_job", { request: { ...source, action: "start", token: "idle" } }],
    ["extension_activity_job", { request: { ...source, action: "resume", token: paused.token } }],
  ]);
});

it("allows only explicit replacements of inactive reports, never controls another active report", async () => {
  const { job, invoke } = setup();
  for (const prior of [other, pausing, running]) {
    invoke.mockResolvedValueOnce(prior);
    await job.inspect();
    await job.start();
    await job.resume();
    if (prior !== running) await job.pause();
    await vi.advanceTimersByTimeAsync(5000);
    expect(job.value()).toEqual(prior);
    expect(invoke).toHaveBeenCalledOnce();
    invoke.mockClear();
  }
  invoke.mockResolvedValueOnce(pausing);
  await job.pause();
  expect(invoke.mock.calls[0][1].request).toMatchObject({ action: "pause", token: running.token });
  expect(job.value()).toEqual(pausing);
  for (const prior of [{ ...other, active: false }, invalid, paused, complete]) {
    invoke.mockClear().mockResolvedValueOnce(prior).mockResolvedValueOnce(complete);
    await job.inspect();
    expect(job.value()).toEqual(prior);
    await job.pause();
    await job.start();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke.mock.calls[1][1].request).toMatchObject({ action: "start", token: prior.token });
  }
});

it.each([true, false])("can pause while counting, and the worker wins when pause returns first = %s", async pauseFirst => {
  const { job, invoke } = setup();
  const worker = deferred(), ack = deferred();
  invoke.mockResolvedValueOnce(paused).mockReturnValueOnce(worker.promise)
    .mockResolvedValueOnce(running).mockReturnValueOnce(ack.promise);
  await job.inspect();
  const run = job.resume();
  await vi.advanceTimersByTimeAsync(319);
  expect(job.value()).toBeUndefined();
  expect(invoke).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(1);
  expect(job.value()).toEqual(running);
  expect(job.working()).toBe(true);
  expect(invoke.mock.calls[2][1].request.action).toBe("inspect");
  expect(invoke.mock.calls[2][1].request).not.toHaveProperty("token");
  const pause = job.pause();
  await Promise.all([job.pause(), job.inspect(), job.resume(), job.start()]);
  expect(invoke.mock.calls[3][1].request).toMatchObject({ action: "pause", token: running.token });
  if (pauseFirst) {
    ack.resolve(pausing);
    await pause;
    expect(job.value()).toEqual(pausing);
    expect(job.working()).toBe(true);
  }
  const done = { ...paused, reason: "requested" };
  worker.resolve(done);
  await run;
  expect(job.value()).toEqual(done);
  expect(job.working()).toBe(false);
  if (!pauseFirst) {
    await job.start();
    ack.resolve(pausing);
    await pause;
  }
  expect(job.value()).toEqual(done);
  expect(job.busy()).toBe(false);
  await vi.advanceTimersByTimeAsync(5000);
  expect(invoke).toHaveBeenCalledTimes(4);
});

it("serializes progress reads and ignores late samples even during a new replacement", async () => {
  const { job, invoke } = setup();
  const worker = deferred(), poll = deferred(), next = deferred();
  invoke.mockResolvedValueOnce(idle).mockReturnValueOnce(worker.promise)
    .mockReturnValueOnce(poll.promise).mockReturnValueOnce(next.promise);
  await job.inspect();
  const start = job.start();
  await vi.advanceTimersByTimeAsync(15000);
  expect(invoke).toHaveBeenCalledTimes(3);
  worker.resolve(complete);
  await start;
  const replace = job.start();
  expect(invoke.mock.calls[3][1].request.token).toBe(complete.token);
  poll.resolve(running);
  await vi.advanceTimersByTimeAsync(0);
  await job.pause();
  expect(job.value()).toBeUndefined();
  next.resolve(paused);
  await replace;
  expect(job.value()).toEqual(paused);
  expect(invoke).toHaveBeenCalledTimes(4);
});

it("bounds status sampling for a slow response and never starts more work", async () => {
  const { job, invoke } = setup();
  const worker = deferred();
  invoke.mockResolvedValueOnce(idle).mockReturnValueOnce(worker.promise).mockResolvedValue(running);
  await job.inspect();
  const start = job.start();
  await vi.advanceTimersByTimeAsync(60000);
  expect(invoke.mock.calls.slice(2).map(args => args[1].request.action)).toEqual(Array(16).fill("inspect"));
  worker.resolve(complete);
  await start;
  expect(job.value()).toEqual(complete);
});

it("withdraws Pause on a stale progress sample and waits for the worker result", async () => {
  const { job, invoke } = setup();
  const worker = deferred();
  invoke.mockResolvedValueOnce(idle).mockReturnValueOnce(worker.promise)
    .mockResolvedValueOnce(running).mockRejectedValueOnce("stale");
  await job.inspect();
  const start = job.start();
  await vi.advanceTimersByTimeAsync(320);
  expect(job.value()).toEqual(running);
  await vi.advanceTimersByTimeAsync(5000);
  expect(job.value()).toBeUndefined();
  expect(job.working()).toBe(true);
  await job.pause();
  expect(invoke).toHaveBeenCalledTimes(4);
  worker.resolve(complete);
  await start;
  expect(job.value()).toEqual(complete);
});

it.each(["reset", "closing", "selection", "package", "revision", "disabled", "dispose"])(
  "drops timers, results and prior authorization on %s", async change => {
    const { job, invoke, select, update, choose, dispose } = setup();
    const worker = deferred();
    invoke.mockResolvedValueOnce(idle).mockReturnValueOnce(worker.promise).mockResolvedValueOnce(running);
    await job.inspect();
    const start = job.start();
    await vi.advanceTimersByTimeAsync(320);
    expect(job.value()).toEqual(running);
    switch (change) {
      case "reset": job.reset(); break;
      case "closing": select(undefined); break;
      case "selection": select({ ...selected, run_id: "run-b" }); break;
      case "package": choose("another.package"); break;
      case "revision": update({ ...snapshot, revision: 4 }); break;
      case "disabled": update({ ...snapshot, packages: [{ ...installed, enabled: false }] }); break;
      case "dispose": dispose(); break;
    }
    expect(job.busy()).toBe(false);
    expect(job.value()).toBeUndefined();
    select(selected);
    choose(groups.id);
    update(snapshot);
    await vi.advanceTimersByTimeAsync(5000);
    worker.resolve(complete);
    await start;
    await Promise.all([job.pause(), job.start(), job.resume()]);
    expect(job.value()).toBeUndefined();
    expect(invoke).toHaveBeenCalledTimes(3);
  });

it("requires new inspection after a failed or uncertain mutation, without exposing error text", async () => {
  const { job, invoke } = setup();
  for (const reason of ["busy", "stale", "unsupported", "unavailable", "private text", undefined]) {
    invoke.mockClear().mockResolvedValueOnce(paused).mockRejectedValueOnce(reason);
    await job.inspect();
    await job.resume();
    expect(job.error()).toBe(reason && reason !== "private text" ? reason : "unavailable");
    expect(job.value()).toBeUndefined();
    await Promise.all([job.start(), job.resume(), job.pause()]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(invoke).toHaveBeenCalledTimes(2);
  }
});

it("accepts an empty final page and rejects invalid identities, states, partitions and unsafe totals", async () => {
  const { job, invoke } = setup();
  const empty = { ...invalid, status: "complete", pages: 1, reason: null };
  invoke.mockResolvedValueOnce(empty);
  await job.inspect();
  expect(job.value()).toEqual(empty);
  for (const data of [
    null, {}, { ...idle, token: running.token }, { ...idle, active: false }, { ...other, active: 1 },
    { ...other, rows: 2 }, { ...running, token: "C".repeat(64) }, { ...running, token: "idle" },
    { ...running, status: "unknown" }, { ...running, package_digest: other.token }, { ...paused, reason: null },
    { ...invalid, reason: "requested" }, { ...invalid, pages: 1 }, { ...paused, status: "complete" },
    { ...running, pages: 15 }, { ...running, pages: 3000 }, { ...complete, pages: Number.MAX_SAFE_INTEGER + 1 },
    { ...running, rows: 2048.5 }, { ...running, groups: { renamed: 2000, tools: 42, errors: 1 } },
    { ...running, ungrouped: 2 }, { ...running, partial: false }, { ...running, scope: "other" },
    { ...running, checkpoint: null }, { ...running, job_id: "private" }, { ...running, schema: 3 },
    { ...empty, rows: 2 ** 53, pages: 2 ** 46, ungrouped: 2 ** 53 },
  ]) {
    invoke.mockResolvedValueOnce(data);
    await job.inspect();
    expect(job.value()).toBeUndefined();
    expect(job.error()).toBe("unavailable");
  }
});
