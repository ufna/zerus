import { describe, expect, it } from "vitest";
import { createRoot } from "solid-js";
import { CATALOG_INTERVAL, createModelServers, INTERVAL, MAX_READS, SETTLE_POLL, type Clock, type Port } from "./modelServers";
import type { ModelServer, ModelServerStatus } from "../bridge";

// Qt's ModelServers::Controller over client/core's hgs calls.

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const server = (name: string, over: Partial<ModelServer> = {}): ModelServer => ({
  name, base_url: "http://x", kind: "openai", ssh: "", has_key: false, up_minutes: 0, contexts: null, status: ["s"], up: ["u"], down: ["d"], logs: [],
  read_only: false, agent_url: "http://x/v1", models_url: "http://x/v1/models", status_text: "s", up_text: "u", down_text: "d", logs_text: "", ...over,
});
const status = (models: { name: string; state: string }[] = []): ModelServerStatus => ({
  error: "", detail: "", error_label: { source: "" }, problem: { source: "" }, source: "command",
  models: models.map((m) => ({ ...m, label: { source: m.state }, since: 0, usable: m.state === "running", can_down: m.state === "running", can_up: m.state === "stopped" })),
  free: -1, total: -1, memory: { source: "" }, low: false, used: 0, raw: [], running: models.filter((m) => m.state === "running").length,
  active: models.filter((m) => m.state === "running").map((m) => m.name),
});

function fixture(over: Partial<Port> = {}) {
  const calls: string[] = [];
  const pending: (() => void)[] = [];
  let now = 1_000;
  const timers = { every: new Map<() => void, number>(), after: [] as (() => void)[] };
  const clock: Clock = {
    now: () => now,
    every: (ms, run) => { timers.every.set(run, ms); return () => timers.every.delete(run); },
    after: (_ms, run) => { timers.after.push(run); },
  };
  const port: Port = {
    list: async () => { calls.push("list"); return [server("a"), server("b"), server("c")]; },
    status: (name) => { calls.push(`status ${name}`); return new Promise((resolve) => pending.push(() => resolve(status([{ name: "m", state: "running" }])))); },
    up: async (s, m) => { calls.push(`up ${s} ${m}`); return { started: true, id: "r1", limit_ms: 60_000, outcome: null }; },
    upResult: async (s, m, id, expired) => { calls.push(`up-result ${id} ${expired}`); return { running: false, outcome: { text: { source: "The start command for %1 on %2 finished with exit code 0. It will not run again automatically.", args: [{ kind: "verbatim", value: m }, { kind: "verbatim", value: s }] }, error: false } }; },
    sessions: async () => ({}),
    down: async (s, m) => { calls.push(`down ${s} ${m}`); return m === "bad" ? { source: "exit %1", args: [{ kind: "verbatim", value: "3" }] } : null; },
    logs: async () => ({ lines: [], truncated: false }),
    save: async () => [server("a")],
    remove: async () => [],
    test: async () => ({ tone: "ok", text: { source: "1 model" }, raw: [] }),
    testLogs: async () => ({ tone: "ok", text: { source: "x" }, raw: [] }),
    session: async (...args) => { calls.push(`session ${args.join(" ")}`); },
    ...over,
  };
  const store = createRoot(() => createModelServers(port, clock));
  return { store, calls, pending, timers, advance: (ms: number) => { now += ms; } };
}

describe("model servers", () => {
  it("shares discovery with Settings and keeps unchanged server identities", async () => {
    const { store, calls } = fixture();
    const discovery = store.refreshList();
    expect(store.refreshList()).toBe(discovery);
    await discovery;
    expect(calls).toEqual(["list"]);
    const first = store.server("a");
    await store.refreshList();
    expect(first).toBeDefined();
    expect(store.server("a")).toBe(first);
  });

  it("reads at most two servers at a time, only while the tab shows, and every minute", async () => {
    const { store, calls, pending, timers } = fixture();
    await store.refreshList();
    expect(store.available()).toBe(true);
    expect(calls).toEqual(["list"]);
    const release = store.watchStatus();
    expect(calls.filter((c) => c.startsWith("status"))).toHaveLength(MAX_READS);
    expect(store.entry("c").reading).toBe(true);
    store.refreshStatus("a");
    expect(calls.filter((c) => c === "status a")).toHaveLength(1);
    pending.shift()!(); await tick();
    expect(calls).toContain("status c");
    expect(store.entry("a").known).toBe(true);
    expect(store.entry("a").status?.running).toBe(1);
    expect([...timers.every.values()]).toEqual([INTERVAL, CATALOG_INTERVAL]);
    release();
    expect(timers.every.size).toBe(0);
  });

  it("an hgs without model servers lists none, so there is no tab", async () => {
    const { store } = fixture({ list: async () => { throw new Error("unknown command"); } });
    await store.refreshList();
    expect(store.listed()).toBe(true);
    expect(store.available()).toBe(false);
  });

  it("does not restore a deleted server from an older discovery", async () => {
    let finish!: (servers: ModelServer[]) => void;
    const { store } = fixture({ list: () => new Promise(resolve => { finish = resolve; }) });
    const pending = store.refreshList();
    await store.remove("a");
    finish([server("a")]);
    await pending;
    expect(store.available()).toBe(false);
  });

  it("rechecks a refused configuration after an older list without probing the new endpoint", async () => {
    const reads: ((list: ModelServer[]) => void)[] = [];
    const { store, calls, pending } = fixture({ list: () => new Promise(resolve => reads.push(resolve)) });
    const stop = store.watchStatus();
    reads.shift()!([server("old")]);
    await tick();
    pending.shift()!();
    await tick();
    const earlier = store.refreshList();
    expect(store.recheckConfigured()).toBe(earlier);
    expect(store.configured()).toEqual([]);
    reads.shift()!([server("obsolete")]);
    await tick();
    expect(store.configured()).toEqual([]);
    reads.shift()!([server("new")]);
    await earlier;
    expect(store.configured().map(row => row.name)).toEqual(["new"]);
    expect(calls).toEqual(["status old"]);
    stop();
  });

  it("shares catalog usage only for visible cards and always reads fresh for confirmation", async () => {
    let calls = 0;
    const { store } = fixture({ sessions: async () => { calls++; return {}; } });
    const first = store.watchStatus();
    const second = store.watchStatus();
    const snapshot = store.catalogSessions("a", 1000);
    first();
    expect(store.catalogSessions("a", 1000 + CATALOG_INTERVAL)).toBe(snapshot);
    await store.sessions("a");
    expect(calls).toBe(2);
    second();
    const release = store.watchStatus();
    expect(store.catalogSessions("a", 1000 + CATALOG_INTERVAL)).not.toBe(snapshot);
    expect(calls).toBe(3);
    release();
  });

  it("shares discovery and timers until the final reader leaves, including settling polls", async () => {
    const { store, timers, calls, pending } = fixture({ variant: async () => null });
    const list = store.refreshList();
    const first = store.watchStatus();
    await list;
    const second = store.watchStatus();
    expect(calls).toEqual(["list", "status a", "status b"]);
    first();
    first();
    await store.variant("a", "m", "medium", false);
    expect([...timers.every.values()]).toEqual([INTERVAL, CATALOG_INTERVAL, SETTLE_POLL]);
    second();
    expect(timers.every.size).toBe(0);
    for (const resolve of pending) resolve();
    await tick();
    expect(store.entry("a").known).toBe(false);
    expect(calls).toEqual(["list", "status a", "status b"]);
    const release = store.watchStatus();
    expect(calls.filter(c => c === "status a")).toHaveLength(2);
    release();
  });

  it("Up detaches and retains its own outcome after the last reader leaves", async () => {
    const { store, calls, timers, pending } = fixture();
    const release = store.watchStatus();
    await tick();
    pending.shift()!();
    await tick();
    expect(store.entry("a").known).toBe(true);
    store.up("a", "m");
    release();
    expect(store.upRunning("a", "m")).toBe(true);
    store.up("a", "m");
    await tick();
    expect(calls.filter((c) => c === "up a m")).toHaveLength(1);
    expect(store.notice()?.text).toBe("Starting m on a. The result will appear here when the command finishes.");
    for (const fire of timers.after.splice(0)) fire();
    await tick();
    expect(calls).toContain("up-result r1 false");
    expect(calls.filter(c => c === "status a")).toHaveLength(1);
    expect(store.entry("a").known).toBe(false);
    expect(store.upRunning("a", "m")).toBe(false);
    expect(store.notice()).toEqual({ text: "The start command for m on a finished with exit code 0. It will not run again automatically.", error: false });
  });

  it("expires old notices without dismissing a newer one", () => {
    const { store, timers } = fixture();
    store.say("one");
    store.say("two", true);
    timers.after.shift()!();
    expect(store.notice()?.text).toBe("two");
    timers.after.shift()!();
    expect(store.notice()).toBeUndefined();
  });

  it("stops queued status reads when the tab closes", async () => {
    const { store, calls, pending } = fixture();
    await store.refreshList();
    const release = store.watchStatus();
    release();
    for (const finish of pending) finish();
    await tick();
    expect(calls).not.toContain("status c");
    expect(store.entry("c").reading).toBe(false);
  });

  it("a refused Up says so at once", async () => {
    const { store } = fixture({
      status: async () => status(),
      up: async () => ({ started: false, id: "", limit_ms: 0, outcome: { text: { source: "Could not start %1 on %2. %3", args: [{ kind: "verbatim", value: "m" }, { kind: "verbatim", value: "a" }, { kind: "verbatim", value: "busy" }] }, error: true } }),
    });
    await store.refreshList();
    store.up("a", "m"); await tick();
    expect(store.notice()).toEqual({ text: "Could not start m on a. busy", error: true });
    expect(store.upRunning("a", "m")).toBe(false);
  });

  it("Down runs once per model, one after the other, and names each failure", async () => {
    const { store, calls } = fixture({ status: async () => status() });
    await store.refreshList();
    await store.down("a", ["m", "bad"]);
    expect(calls.filter((c) => c.startsWith("down"))).toEqual(["down a m", "down a bad"]);
    expect(store.notice()).toEqual({ text: "Stop failed on a. bad: exit 3", error: true });
    await store.down("a", ["m"]);
    expect(store.notice()).toEqual({ text: "The stop command ran once on a.", error: false });
  });

  it("a new session starts through hgs and says so", async () => {
    const { store, calls } = fixture();
    await store.startSession("codex", "/work/app", "small", "a", "small");
    expect(calls.at(-1)).toBe("session codex /work/app small a small");
    expect(store.notice()?.text).toBe("Starting small on a with codex…");
  });
});

it("keeps a pending session read across page churn but discards hidden results", async () => {
  let calls = 0;
  let finish!: (users: Record<string, string[]>) => void;
  const { store } = fixture({ sessions: () => {
    calls++;
    return new Promise(resolve => { finish = resolve; });
  } });
  const start = store.watchStatus();
  await tick();
  const first = store.catalogSessions("a", 1000);
  start();
  for (let i = 1; i <= 20; i++) {
    const stop = store.watchStatus();
    await tick();
    expect(store.catalogSessions("a", 1000 + i * INTERVAL)).toBe(first);
    stop();
  }
  expect(calls).toBe(1);
  finish({});
  await first;
  const stop = store.watchStatus();
  expect(store.catalogSessions("a", 1000)).not.toBe(first);
  expect(calls).toBe(2);
  stop();
  finish({});
});

it("coalesces repeated reactivation into a single new discovery after an obsolete read", async () => {
  const reads: ((list: ModelServer[]) => void)[] = [];
  const { store } = fixture({ list: () => new Promise(resolve => reads.push(resolve)) });
  const first = store.refreshList();
  for (let i = 0; i < 50; i++) {
    store.suspendDiscovery();
    expect(store.refreshList()).toBe(first);
  }
  expect(reads.length).toBe(1);
  reads.shift()!([server("obsolete")]);
  await tick();
  expect(store.listed()).toBe(false);
  expect(store.available()).toBe(false);
  expect(reads.length).toBe(1);
  reads.shift()!([server("current")]);
  await first;
  expect(store.servers().map(s => s.name)).toEqual(["current"]);
});
