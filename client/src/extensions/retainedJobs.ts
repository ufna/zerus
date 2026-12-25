import { invoke } from "@tauri-apps/api/core";
import { createComputed, createSignal, on, onCleanup } from "solid-js";
import {
  createRetainedSource, retainedCounts, retainedFailure,
  type Failure, type Report, type RetainedSelection, type RetainedSource,
} from "./retainedActivity";

export type { Failure } from "./retainedActivity";

type Phase =
  | { status: "running" | "pausing" | "complete"; reason: null }
  | { status: "paused"; reason: "requested" | "budget" | "busy" | "interrupted" | "source_unavailable" }
  | { status: "invalid"; reason: "source_changed" | "retention_gap" };

export type SavedReport = { schema: 2; scope: "retained_activity" } & (
  | { status: "idle"; token: "idle" }
  | { status: "other"; token: string; active: boolean }
  | (Report & Phase & { token: string; pages: number; package_digest: string })
);

type Action = "inspect" | "start" | "resume" | "pause";
type Result = { value: SavedReport; error?: undefined } | { error: Failure; value?: undefined };
type State = { value?: SavedReport; error?: Failure; working?: boolean; control?: boolean };

function phase(status: unknown, reason: unknown): Phase | undefined {
  if (status === "paused" && (reason === "requested" || reason === "budget" || reason === "busy" ||
      reason === "interrupted" || reason === "source_unavailable")) return { status, reason };
  if (status === "invalid" && (reason === "source_changed" || reason === "retention_gap")) return { status, reason };
  if (reason === null && (status === "running" || status === "pausing" || status === "complete")) return { status, reason };
}

function decode(source: RetainedSource, raw: unknown): SavedReport | undefined {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;
  const data = raw as Record<string, unknown>;
  const { schema, scope, status, token, active, pages } = data;
  if (schema !== 2 || scope !== "retained_activity") return;
  if (status === "idle") {
    if (token === "idle" && Object.keys(data).length === 4) return { schema, scope, status, token };
    return;
  }
  if (typeof token !== "string" || !/^[a-f0-9]{64}$/.test(token)) return;
  if (status === "other") {
    if (typeof active === "boolean" && Object.keys(data).length === 5) return { schema, scope, status, token, active };
    return;
  }
  const state = phase(status, data.reason);
  const counts = retainedCounts(source, data, ["status", "reason", "token", "pages"]);
  if (!state || !counts || typeof pages !== "number" || !Number.isSafeInteger(pages) ||
      pages < Math.ceil(counts.rows / 128)) return;
  if (status === "invalid" ? pages !== 0 : pages < 1 || (status !== "complete" && pages > counts.rows)) return;
  return { schema, scope, ...state, token, pages, package_digest: source.digest, ...counts };
}

async function request(source: RetainedSource, action: Action, token?: string): Promise<Result> {
  const { selection, revision, id, digest } = source;
  try {
    const raw = await invoke<unknown>("extension_activity_job", {
      request: { ...selection, revision, id, digest, action, ...(token === undefined ? {} : { token }) },
    });
    const value = decode(source, raw);
    if (value && (action === "inspect" || (value.status !== "idle" && value.status !== "other"))) return { value };
    return { error: "unavailable" };
  } catch (reason) { return { error: retainedFailure(reason) }; }
}

function allowed(action: Action, value: SavedReport | undefined) {
  switch (action) {
    case "inspect": return true;
    case "pause": return value?.status === "running";
    case "resume": return value?.status === "paused";
    case "start": return !!value && value.status !== "running" && value.status !== "pausing" &&
      !(value.status === "other" && value.active);
  }
}

export function createRetainedJob(selection: () => RetainedSelection | undefined, id: () => string) {
  const target = createRetainedSource(selection, id);
  const [state, setState] = createSignal<State>({});
  let alive = true, generation = 0;
  let stopUpdates: (() => void) | undefined;

  function reset() {
    generation++;
    stopUpdates?.();
    stopUpdates = undefined;
    setState({});
  }
  createComputed(on(target, reset, { defer: true }));
  onCleanup(() => { alive = false; reset(); });

  // One explicit run is finite. Sample only its progress, with at most
  // one inspection outstanding, never a new command or an idle timer.
  function watch(source: RetainedSource) {
    let stopped = false, remaining = 16;
    let timer = setTimeout(poll, 320);
    async function poll() {
      if (stopped) return;
      const { value, error } = await request(source, "inspect");
      if (stopped) return;
      // The first sample can still be the report being replaced. Only the
      // command's own response can authorize a replacement or another run.
      if (value?.status === "running" || value?.status === "pausing") setState({ working: true, value });
      else if (error !== "busy") {
        // A superseded or unverifiable sample no longer authorizes Pause.
        setState({ working: true });
        if (error) return;
      }
      if (!stopped && --remaining) timer = setTimeout(poll, 320);
    }
    return () => { stopped = true; clearTimeout(timer); };
  }

  async function send(action: Action) {
    if (!alive) return;
    const source = target(), prior = state();
    if (!source || prior.control || (prior.working && action !== "pause") || !allowed(action, prior.value)) return;
    const run = action === "start" || action === "resume";
    const duringRun = !!prior.working;
    const mine = duringRun ? generation : ++generation;
    const current = () => alive && target() === source && generation === mine;
    stopUpdates?.();
    stopUpdates = undefined;
    setState({ working: run || duringRun, control: !run });
    if (!current()) return;
    if (run) stopUpdates = watch(source);
    const result = await request(source, action, action === "inspect" ? undefined : prior.value?.token);
    if (!current()) return;
    if (run) {
      stopUpdates?.();
      stopUpdates = undefined;
      // A late pause acknowledgement must not replace the worker's result.
      setState({ ...result, control: state().control });
    } else if (duringRun && !state().working) {
      setState({ ...state(), control: false });
    } else {
      setState({ ...result, working: duringRun });
    }
  }

  return {
    busy: () => !!(state().control || state().working), working: () => !!state().working,
    error: () => state().error, value: () => state().value,
    inspect: () => send("inspect"), start: () => send("start"), resume: () => send("resume"),
    pause: () => send("pause"), reset,
  };
}
