import { invoke } from "@tauri-apps/api/core";
import { createSignal, untrack } from "solid-js";
import { tr } from "../i18n";
import type { SearchHost } from "./content-search-model";

export interface IndexStatus {
  progress: { state: "cold" | "starting" | "running" | "paused" | "complete" | "unavailable";
    started: number | null; elapsed_seconds: number | null; remaining_bytes: number | null; pass_seconds: number };
  coverage: { messages: number; unavailable_sources: number; partial_sources?: number | null; missing_sources?: number | null; evicted: boolean; used_bytes: number; file_cap_bytes: number };
  catalog: { pending_paths: number; queued_paths: number; discovery: string; decoder_pending: boolean;
    replay_pending: boolean; fts_migration_pending: boolean; unsupported_native: boolean };
}
export interface IndexJob extends SearchHost {
  status?: IndexStatus; loading?: boolean; failed?: boolean; failure?: ReturnType<typeof indexFailure>; estimate?: number; finished?: boolean;
  manual?: boolean; queried?: boolean; lastStart?: number; lastCheck?: number; beforePass?: string;
  sample?: { bytes: number; elapsed: number };
}

// Only expose known categories. Peer stderr can contain private paths.
export function indexFailure(error: unknown) {
  const message = String(error);
  if (message.includes("Search index directory must be private and owned by this user")) return "owner";
  if (message.includes("Search index creation owner unavailable")) return "creation";
  if (/Search index file(s must be private| is not private)/.test(message)) return "permissions";
  if (message.includes("does not have this read")) return "unsupported";
  if (message.includes("did not answer in time")) return "timeout";
  return "unknown";
}

export function historyCounts(c: IndexStatus["coverage"]) {
  const total = c.unavailable_sources;
  if (c.partial_sources == null || c.missing_sources == null) return { partial: 0, missing: 0, other: total };
  const partial = Math.min(total, c.partial_sources);
  const missing = Math.min(total - partial, c.missing_sources);
  return { partial, missing, other: total - partial - missing };
}

export const working = (job: IndexJob) => job.online && !job.failed &&
  (job.status?.progress.state === "running" || job.status?.progress.state === "starting");

// Estimate only the measured tail of this pass. New input, a different pass,
// migration, or a pause invalidates the sample.
export function updateJob(job: IndexJob, status: IndexStatus): IndexJob {
  const { progress: p, catalog: c } = status;
  const next: IndexJob = { computer: job.computer, machine: job.machine, online: job.online, status,
    manual: job.manual && (p.state === "starting" || p.state === "running"),
    lastStart: job.lastStart, beforePass: job.beforePass, lastCheck: Date.now(),
    finished: p.state === "complete" && (working(job) || job.finished) };
  if (p.state !== "running" || !p.started || !p.remaining_bytes || p.elapsed_seconds == null ||
      c.discovery !== "complete" || c.decoder_pending || c.replay_pending || c.fts_migration_pending) return next;
  const start = job.sample;
  const bytes = p.remaining_bytes, elapsed = p.elapsed_seconds;
  if (!start || job.status?.progress.started !== p.started || job.status?.catalog.queued_paths !== c.queued_paths ||
      bytes > (job.status?.progress.remaining_bytes ?? 0) || elapsed < start.elapsed) {
    next.sample = { bytes, elapsed };
  } else {
    next.sample = start;
    if (elapsed - start.elapsed >= 5 && bytes < start.bytes && bytes !== job.status?.progress.remaining_bytes)
      next.estimate = Math.ceil(bytes * (elapsed - start.elapsed) / (start.bytes - bytes));
  }
  return next;
}

const [jobs, setJobs] = createSignal<IndexJob[]>([]);
const [machines, setMachines] = createSignal<SearchHost[]>([]);
export const [indexOpen, setIndexOpen] = createSignal(false);
// Routine work is silent. The result list opens the same details on demand.
export const visibleJobs = () => jobs().filter((job) => job.manual || (indexOpen() &&
  machines().some((host) => host.computer === job.computer)));
export const resultJobs = () => jobs().filter((job) => machines().some((h) => h.computer === job.computer));
const pending = new Map<string, boolean>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();
const inFlight = new Set<string>();
const byId = (id: string) => untrack(jobs).find((job) => job.computer === id);
const change = (id: string, fn: (job: IndexJob) => IndexJob) =>
  setJobs((old) => old.map((job) => job.computer === id ? fn(job) : job));

function schedule(id: string, ms: number, resume = false) {
  if (timers.has(id) || pending.has(id)) return;
  timers.set(id, setTimeout(() => { timers.delete(id); enqueue(id, resume); }, ms));
}

const checkpoint = (s?: IndexStatus) => s && JSON.stringify([s.catalog.pending_paths, s.catalog.queued_paths,
  s.progress.remaining_bytes, s.coverage.messages, s.catalog.replay_pending, s.catalog.decoder_pending,
  s.catalog.fts_migration_pending]);

// Coalesce an initial catalog and incoming history changes. A stream of
// events cannot postpone the first pass or start a second concurrent worker.
let localDirty = false;
export function localHistoryChanged() {
  if (!byId("")) setJobs((old) => old.length < 32 ? [...old, { computer: "", machine: tr("This computer"), online: true }] : old);
  localDirty = true;
  const job = byId("");
  if (job && !working(job) && !inFlight.has(""))
    schedule("", Math.max(10_000, (job.lastStart ?? 0) + 60_000 - Date.now()), true);
}
function enqueue(id: string, resume: boolean) {
  if (!byId(id)?.online) return;
  clearTimeout(timers.get(id)); timers.delete(id);
  pending.set(id, resume || !!pending.get(id));
  drain();
}
function drain() {
  for (const [id, resume] of pending) {
    if (inFlight.size >= 2) break;
    if (inFlight.has(id)) continue;
    pending.delete(id);
    if (!byId(id)?.online) continue;
    inFlight.add(id);
    if (resume) {
      if (!id) localDirty = false;
      change(id, (job) => ({ ...job, loading: true, failed: false, lastStart: Date.now(), beforePass: checkpoint(job.status) }));
    }
    void invoke<IndexStatus>("content_search_index", { computer: id, resume }).then((status) => {
      const queried = byId(id)?.queried;
      change(id, (job) => updateJob(job, status));
      const job = byId(id);
      if (!job) return;
      if (working(job)) {
        schedule(id, indexOpen() ? (id ? 5500 : 3000) : 15_000);
      } else if (status.progress.state !== "unavailable") {
        // Continue a finite pass only while it makes progress. A permanent
        // source error or unsupported peer must never cause a retry loop.
        const more = status.progress.state === "paused" || status.progress.state === "cold";
        const fresh = !id && localDirty;
        const stale = queried && !resume && status.catalog.discovery !== "complete";
        const watching = !id || machines().some((m) => m.computer === id && m.online);
        if (watching && (fresh || (more && checkpoint(status) !== job.beforePass) || stale))
          schedule(id, Math.max(5000, (job.lastStart ?? 0) + 60_000 - Date.now()), true);
      }
    }).catch((error) => {
      change(id, (job) => ({ ...job, loading: false, failed: true, failure: indexFailure(error) }));
    }).finally(() => { inFlight.delete(id); drain(); });
  }
}
export const resumeIndex = (id: string) => {
  change(id, (job) => ({ ...job, manual: true }));
  enqueue(id, true);
};
export const retryIndex = (id: string) => enqueue(id, false);

export function searchMachines(hosts: SearchHost[]) {
  setMachines(hosts);
  setJobs((old) => old.flatMap((job) => {
    const host = hosts.find((h) => h.computer === job.computer);
    if (!host) return !job.computer || working(job) || job.loading || inFlight.has(job.computer) ? [job] : [];
    return [{ ...job, ...host }];
  }));
  for (const host of hosts) if (!host.online && !byId(host.computer)) {
    setJobs((old) => old.length < 32 ? [...old, host] : old);
  }
}

// No polling at idle. Keep a recent status across successive keystrokes.
export function monitorIndex(computer: string, machine: string) {
  if (!untrack(machines).some((m) => m.computer === computer && m.online)) return;
  if (!byId(computer)) {
    if (untrack(jobs).length >= 32) return;
    setJobs((old) => [...old, { computer, machine, online: true }]);
  } else change(computer, (job) => ({ ...job, finished: false }));
  const job = byId(computer);
  if (job && Date.now() - (job.lastCheck ?? 0) > 10_000) {
    change(computer, (job) => ({ ...job, queried: true }));
    schedule(computer, 400);
  }
}
