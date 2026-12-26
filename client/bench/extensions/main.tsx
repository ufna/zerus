// An explicit browser benchmark. The regular entry point never imports this.
import { mockIPC } from "@tauri-apps/api/mocks";
import { batch } from "solid-js";
import { render } from "solid-js/web";
import { inTauri } from "../../src/bridge";
import sample from "../../src/extensions/examples/background.json";
import { packages } from "../../src/extensions/packages";
import { afterNextPaint, summarize, timerResolution } from "../../src/perf/scenarios";
import { applyBatch, catalog } from "../../src/store/catalog";
import { draftKey } from "../../src/store/draftKeys";
import { applyGrouping } from "../../src/store/organization";
import { settingsReady } from "../../src/store/settings";
import { composerView, machineMeta, rowOut } from "../../src/store/testing";
import { selectedKey, setPage, setSelectedKey, stateFilter } from "../../src/store/ui";
import { emptyAccounts, emptyBatch, type Batch, type SessionRef } from "../../src/types";
import { SessionList } from "../../src/ui/sessions/SessionList";
import { filterCounts, shownSummary } from "../../src/ui/sessions/model";
import type { connect, Link } from "./network";
import "../../src/ui/styles/base.css";
import "../../src/ui/styles/app.css";
import "../../src/ui/styles/sessions.css";
import "../../src/ui/styles/client.css";

const hosts = Array.from({ length: 100 }, (_, i) => i ? "example-" + i : "");
const projects = 500;
const total = hosts.length * projects;
type Network = ReturnType<typeof connect>;
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
function check(ok: unknown, detail: string): asserts ok {
  if (!ok) throw new Error(detail);
}

function apply(part: Partial<Batch>) {
  const update = { ...emptyBatch(), ...part };
  batch(() => { applyBatch(update); applyGrouping(update); });
}

// Exactly one session in each project per computer. Generate the same 50
// Background sessions per computer, distributed over different projects.
async function seed(network?: Network) {
  const header = (id: string) => ({
    id, name: id, color: null, accessible: true, collapsed: false, is_default: id === "ungrouped", palette: 0,
  });
  apply({
    grouping: {
      loaded: true, default_project: "ungrouped", ready: true, reason: null, busy: false,
      status: "", status_error: false, conflicts: 0,
      headers: [...Array.from({ length: projects }, (_, p) => header("p" + p)), header("ungrouped")],
    },
    computers: hosts.map(computer => ({ computer, status: "live", attempt: 0 })),
    machines: hosts.map((computer, i) => ({ computer, machine: machineMeta(computer || "example-0", {}, { machine_id: "fixture-" + i }) })),
  });
  if (network) await network.seed();
  else for (const [h, computer] of hosts.entries()) {
    const upserts = Array.from({ length: projects }, (_, p) => {
      const i = h * projects + p;
      const background = (h + p) % 10 === 0;
      return rowOut(computer, i, {
        project: "p" + p, state: "running", run_id: "run-" + i, conversation_id: "conv-" + i,
        status: background ? "background" : "ready", background: background ? 1 : 0, activity: "idle",
      });
    });
    apply({ upserts, groups: upserts.map(({ key }, p) => ({ computer, key, group: "p" + p, rank: (h + 1) * 1024 })) });
    if (h % 4 === 3) await afterNextPaint();
  }
  check(Object.keys(catalog.computers).length === hosts.length && filterCounts().all === total, "Incomplete fixture");
}

// Use the real package reader and listeners, intercept only the IPC boundary.
// Keep per-command counters, never store the request arguments or row data.
const topic = "extension-packages-changed";
function fixtureIPC(network?: Network) {
  let enabled = false, revision = 0;
  const unexpected = new Set<string>();
  const commands: Record<string, number> = {};
  const listeners = new Map<number, string>();
  mockIPC((command, data) => {
    const { event, handler, eventId } = (data ?? {}) as { event: string; handler: number; eventId: number };
    const key = command.startsWith("plugin:event|") ? command + ":" + event : command;
    commands[key] = (commands[key] ?? 0) + 1;
    switch (command) {
      case "plugin:event|listen":
        listeners.set(handler, event);
        return handler;
      case "plugin:event|unlisten":
        if (listeners.get(eventId) !== event) unexpected.add("mismatched subscription");
        listeners.delete(eventId);
        return;
      case "extension_packages_list":
        return { revision, packages: [{ manifest: sample, digest: "a".repeat(64), source: "local", enabled, previous: null }] };
      case "account_filters_view": return emptyAccounts();
      case "session_list_preview": return [];
      case "composer_open": {
        check(network, "Composer open outside the network workload");
        const { session } = data as { session: SessionRef | null };
        return session ? { ...composerView(draftKey(session)), handle: commands[command] } : null;
      }
      case "composer_edit":
        check(network, "Composer edit outside the network workload");
        return;
      case "voice_video":
      case "voice_support":
        check(network, "Voice probe outside the network workload");
        return { available: false, reason: "Synthetic composer" };
      case "cancel_content_search":
      case "reset_archive_pages":
      case "catalog_demand":
      case "git_rows": return;
      default: unexpected.add(command); throw new Error("Unexpected desktop command " + command);
    }
  });
  return {
    begin(on: boolean) { enabled = on; revision++; },
    subscriptions: () => [...listeners.values()].filter(name => name === topic).length,
    delta(before: Record<string, number>) {
      check(!unexpected.size, "Unexpected IPC " + [...unexpected].join(", "));
      return Object.fromEntries(Object.entries(commands).filter(([k, v]) => v !== (before[k] ?? 0))
        .map(([k, v]) => [k, v - (before[k] ?? 0)]));
    },
    snapshot: () => ({ ...commands }),
  };
}

function press(tree: HTMLElement, key: string) {
  tree.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
}

const delays = [0, 7, 3, 11, 5, 9];
const phases = ["live", "reconnecting", "restored"] as const;
const samples = () => ({ synchronous: [] as number[], nextFrame: [] as number[], nextTask: [] as number[] });
const describe = (values: ReturnType<typeof samples>) =>
  Object.fromEntries(Object.entries(values).map(([name, list]) => [name, summarize(list)]));

async function keys(tree: HTMLElement, count: number, pooled?: ReturnType<typeof samples>) {
  const timings = samples();
  for (let i = 0; i < count; i++) {
    await sleep(delays[i % delays.length]);
    const old = selectedKey();
    const start = performance.now();
    press(tree, i % 24 < 12 ? "ArrowDown" : "ArrowUp");
    timings.synchronous.push(performance.now() - start);
    requestAnimationFrame(() => timings.nextFrame.push(performance.now() - start));
    timings.nextTask.push((await afterNextPaint()) - start);
    // Check delivery outside the timer. Dropped events must not look fast.
    const picked = tree.querySelector<HTMLElement>('.vrow[aria-selected="true"]');
    check(picked && picked.dataset.key === selectedKey() && old !== selectedKey(), "Selection did not advance");
    const box = picked.getBoundingClientRect(), panel = tree.getBoundingClientRect();
    check(box.height && box.bottom > panel.top && box.top < panel.bottom, "Selected row outside the viewport");
  }
  check(timings.nextFrame.length === count && tree.querySelectorAll(".vrow").length <= 32, "Invalid frame count or unbounded viewport");
  if (pooled) {
    pooled.synchronous.push(...timings.synchronous);
    pooled.nextFrame.push(...timings.nextFrame);
    pooled.nextTask.push(...timings.nextTask);
  }
  return describe(timings);
}

async function trial(ipc: ReturnType<typeof fixtureIPC>, enabled: boolean, pooled: ReturnType<typeof samples>[],
  checkView: boolean, network?: Network, pair = 1) {
  setSelectedKey(undefined);
  ipc.begin(enabled);
  const initial = ipc.snapshot();
  const dispose = render(() => <SessionList />, document.getElementById("root")!);
  const measured = [];
  let idle, viewportHeight, setupCommands, inputAndConnectionCommands;
  try {
    await afterNextPaint();
    const tree = document.querySelector<HTMLElement>(".sp-scroll")!;
    const view = document.querySelector<HTMLButtonElement>(".session-view");
    check(!!view === enabled && packages.snapshot()?.packages[0].enabled === enabled, "Missing package comparison");
    check(ipc.subscriptions() === 1 && stateFilter() === "all", "Wrong initial state");
    tree.focus();
    press(tree, "Home");
    await afterNextPaint();
    await keys(tree, 24); // Exclude warm-up from measurements. Return to the first card.
    viewportHeight = tree.clientHeight;
    setupCommands = ipc.delta(initial);
    const warm = ipc.snapshot();
    for (const [index, phase] of phases.entries()) {
      if (network) {
        measured.push(await network.phase(phase, enabled, tree, view, pair));
        continue;
      }
      const start = performance.now();
      if (phase !== "live") {
        apply({ computers: hosts.slice(-20).map(computer => ({ computer,
          status: phase === "reconnecting" ? "reconnecting" : "live", attempt: phase === "reconnecting" ? 1 : 0 })) });
      }
      const updateMs = phase === "live" ? null : performance.now() - start;
      await afterNextPaint();
      const background = phase === "reconnecting" ? 4000 : 5000;
      check(filterCounts().all === total && filterCounts().background === background, "Stale connection counts");
      if (view) check(view.textContent?.includes(String(background)), "Stale extension badge");
      measured.push({ phase, background, updateMs, inputMs: await keys(tree, 48, pooled[index]) });
    }
    await sleep(200); // Let the viewport's ordinary debounced hints settle.
    const before = ipc.snapshot();
    const started = performance.now();
    const io = network ? await network.idle() : await sleep(1000);
    const windowMs = performance.now() - started;
    const calls = ipc.delta(before);
    check(!Object.keys(calls).length && ipc.subscriptions() === 1, "IPC while idle " + JSON.stringify(calls));
    idle = { windowMs, calls, packageSubscriptions: ipc.subscriptions(), io };
    inputAndConnectionCommands = ipc.delta(warm);
    // Exercise the extra filter only after the final trial. Its model rebuild
    // must not change the workload for any subsequent comparison.
    if (checkView) {
      check(view, "Missing final view");
      view.click();
      await afterNextPaint();
      check(stateFilter() === "background" && shownSummary().shown === 5000, "Extension filter did not apply");
      view.click();
      await afterNextPaint();
      check(stateFilter() === "all" && shownSummary().shown === total, "Extension filter did not clear");
    }
  } finally { dispose(); }
  await afterNextPaint();
  const commands = ipc.delta(initial);
  check(commands.extension_packages_list === 1 && commands["plugin:event|listen:" + topic] === 1
    && commands["plugin:event|unlisten:" + topic] === 1 && ipc.subscriptions() === 0 && !packages.snapshot(),
    "Package reads or subscriptions escaped the viewer lifetime");
  return { enabled, phases: measured, idle, viewportHeight, setupCommands, inputAndConnectionCommands, checkView, allCommands: commands };
}

async function run({ runs = 3, fleet }: { runs?: number; fleet?: Link } = {}) {
  check(!inTauri() && Number.isInteger(runs) && runs >= 1 && runs <= 5, "Use a fresh browser page and 1–5 pairs");
  await settingsReady;
  setPage("sessions");
  const network = fleet ? (await import("./network")).connect(fleet, hosts, apply) : undefined;
  const ipc = fixtureIPC(network);
  await seed(network);
  const trials = [];
  const byMode = [false, true].map(enabled => ({ enabled, timings: phases.map(samples) }));
  for (let i = 0; i < runs; i++) {
    // Alternate the order and always end on the enabled case.
    for (const mode of (runs - i) % 2 ? byMode : [...byMode].reverse()) {
      trials.push({ pair: i + 1, ...await trial(ipc, mode.enabled, mode.timings, i + 1 === runs && mode.enabled, network, i + 1) });
    }
  }
  const pooled = network ? network.summary() : byMode.map(({ enabled, timings }) => ({
    enabled, phases: timings.map((t, i) => ({ phase: phases[i], inputMs: describe(t) })),
  }));
  return { harness: "SessionList synthetic Background package comparison", platform: { representative: false },
    timerResolutionMs: timerResolution(), hosts: hosts.length, sessions: total, projects, pooled, trials };
}
Object.assign(globalThis, { zerusPerf: { run } });
