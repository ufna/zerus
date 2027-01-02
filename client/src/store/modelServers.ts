import { createSignal } from "solid-js";
import { tr } from "../i18n";
import { trText, type Text } from "../text";
import {
  modelServerDelete, modelServerDown, modelServerLogs, modelServerSave, modelServerSession, modelServerSessions, modelServerStatus,
  modelServersList, modelServerTest, modelServerTestLogs, modelServerUp, modelServerUpResult, modelServerVariant,
  type ModelServer, type ModelServerForm, type ModelServerLogs, type ModelServerStatus, type ModelServerTest,
  type ModelServerUpPoll, type ModelServerUpStart,
} from "../bridge";

// Servers on this computer and
// their status. While the tab shows, each server is read every 60 s, at most
// two reads at a time and never two of one server; Up, Down and Logs run
// once when asked. client/core reads every reply (model_servers.rs).

export interface Port {
  list(): Promise<ModelServer[]>;
  status(server: string): Promise<ModelServerStatus>;
  up(server: string, model: string): Promise<ModelServerUpStart>;
  upResult(server: string, model: string, id: string, expired: boolean): Promise<ModelServerUpPoll>;
  sessions(server: string): Promise<Record<string, string[]>>;
  down(server: string, model: string): Promise<Text | null>;
  /** model-catalog/2: a confirmed variant change; a running service restarts. */
  variant?(server: string, model: string, variant: string, restart: boolean): Promise<Text | null>;
  logs(server: string, model: string): Promise<ModelServerLogs>;
  save(form: ModelServerForm): Promise<ModelServer[]>;
  remove(name: string): Promise<ModelServer[]>;
  test(form: ModelServerForm, what: "api" | "status"): Promise<ModelServerTest>;
  testLogs(form: ModelServerForm, model: string): Promise<ModelServerTest>;
  session(agent: string, folder: string, tag: string, server: string, model: string): Promise<void>;
}

export interface Clock {
  now(): number;
  every(ms: number, run: () => void): () => void;
  after(ms: number, run: () => void): void;
}

const realClock: Clock = {
  now: () => Date.now(),
  every: (ms, run) => { const id = setInterval(run, ms); return () => clearInterval(id); },
  after: (ms, run) => { setTimeout(run, ms); },
};

export interface StatusEntry { known: boolean; reading: boolean; status?: ModelServerStatus; readAt: number }
export interface Notice { text: string; error: boolean }

export const MAX_READS = 2;
export const INTERVAL = 60_000;
export const UP_POLL = 5_000;
/** a catalog server is read every 8 s while the tab shows. */
export const CATALOG_INTERVAL = 8_000;
/** After an action, a catalog server is read until no service is starting or stopping. */
export const SETTLE_POLL = 5_000;
export const SETTLE_LIMIT = 20 * 60_000;

/** A core Text error, an Error or anything else, as words. */
export function words(error: unknown): string {
  if (error && typeof error === "object" && "source" in error) return trText(error as Text);
  return error instanceof Error ? error.message : String(error);
}

export function createModelServers(port: Port, clock: Clock = realClock) {
  const [servers, setServers] = createSignal<ModelServer[]>([]);
  const [listed, setListed] = createSignal(false);
  const [listStale, setListStale] = createSignal(false);
  const [statuses, setStatuses] = createSignal<Record<string, StatusEntry>>({});
  const [upping, setUpping] = createSignal<ReadonlySet<string>>(new Set());
  const [notice, setNoticeSignal] = createSignal<Notice>();
  let listing: Promise<void> | undefined;
  let listVersion = 0;
  let requestedVersion = 0;
  let metadataOnly: number | undefined;
  let readers = 0, stop: (() => void) | undefined, stopCatalog: (() => void) | undefined;
  const queue: string[] = [];
  const reading = new Set<string>();
  const invalidated = new Set<string>();
  const settling = new Map<string, () => void>();
  const usage = new Map<string, { at: number; pending: boolean; read: ReturnType<Port["sessions"]> }>();

  const server = (name: string) => servers().find((s) => s.name === name);
  const entry = (name: string): StatusEntry => statuses()[name] ?? { known: false, reading: false, readAt: 0 };
  const setEntry = (name: string, value: StatusEntry) => setStatuses({ ...statuses(), [name]: value });
  let noticeId = 0;
  const say = (text: string, error = false) => {
    const id = ++noticeId;
    setNoticeSignal(text ? { text, error } : undefined);
    if (text) clock.after(error ? 8000 : 5000, () => { if (id === noticeId) setNoticeSignal(undefined); });
  };
  const upKey = (s: string, m: string) => `${s}\n${m}`;

  function adopt(list: ModelServer[], readStatus = true) {
    const previous = new Map(servers().map((s) => [s.name, s]));
    const names = new Set<string>();
    // Solid's list keeps the focused row when an unchanged server is read again.
    setServers(list.map((s) => {
      const old = previous.get(s.name);
      if (!old || JSON.stringify(old) !== JSON.stringify(s)) return s;
      names.add(s.name);
      return old;
    }));
    setListStale(false);
    setListed(true);
    setStatuses(Object.fromEntries(Object.entries(statuses()).filter(([name]) => names.has(name))));
    for (const name of usage.keys()) if (!names.has(name)) usage.delete(name);
    // A page that shows reads a server it has not read yet, once.
    if (readStatus && readers) for (const s of list) if (!entry(s.name).known) refreshStatus(s.name);
  }

  function pump() {
    while (reading.size < MAX_READS && queue.length) {
      const name = queue.shift()!;
      const target = server(name);
      if (!target) continue;
      reading.add(name);
      port.status(name)
        .then((status) => ({ known: true, reading: false, status, readAt: clock.now() }))
        .catch((error): StatusEntry => ({ known: true, reading: false, readAt: clock.now(), status: failedStatus(words(error)) }))
        .then((value) => {
          reading.delete(name);
          if (invalidated.delete(name) || server(name) !== target) changed(name);
          else setEntry(name, value);
          pump();
        });
    }
  }

  function refreshStatus(name: string) {
    if (!readers || !server(name) || reading.has(name) || queue.includes(name)) return;
    queue.push(name);
    setEntry(name, { ...entry(name), reading: true });
    pump();
  }
  // An operation can finish after the page closes. Invalidate an older
  // in-flight snapshot without starting another read for a hidden page.
  function changed(name: string) {
    if (!server(name)) return;
    if (reading.has(name)) invalidated.add(name);
    else if (readers) refreshStatus(name);
    else setEntry(name, { known: false, reading: false, readAt: 0 });
  }
  const refreshAll = () => { for (const s of servers()) refreshStatus(s.name); };
  const catalogServer = (s: ModelServer) => s.protocol === "model-catalog/2";
  const refreshCatalogs = () => { for (const s of servers()) if (catalogServer(s)) refreshStatus(s.name); };
  /** After an action: read again until no service is starting or stopping, within SETTLE_LIMIT. */
  function settle(target: string) {
    if (!readers || !server(target)) return;
    const until = clock.now() + SETTLE_LIMIT;
    settling.get(target)?.();
    const cancel = clock.every(SETTLE_POLL, () => {
      const moving = entry(target).status?.models.some((m) => m.state === "loading" || m.state === "stopping");
      if (!server(target) || clock.now() >= until || (!moving && !entry(target).reading)) {
        cancel();
        settling.delete(target);
        return;
      }
      refreshStatus(target);
    });
    settling.set(target, cancel);
  }

  function pollUp(target: string, model: string, id: string, until: number) {
    clock.after(UP_POLL, () => {
      void port.upResult(target, model, id, clock.now() >= until).then((poll) => {
        if (poll.running) { pollUp(target, model, id, until); return; }
        finishUp(target, model, poll.outcome);
      }, (error) => finishUp(target, model, { text: { source: "%1", args: [{ kind: "verbatim", value: words(error) }] }, error: true }));
    });
  }
  function finishUp(target: string, model: string, outcome: { text: Text; error: boolean } | null) {
    const next = new Set(upping()); next.delete(upKey(target, model)); setUpping(next);
    if (outcome) say(trText(outcome.text), outcome.error);
    changed(target);
  }

  /** Discovery, Settings and the first visible page can arrive together. */
  function refreshList() {
    requestedVersion = listVersion;
    return listing ??= discover();
  }

  async function discover() {
    let readingVersion: number;
    try {
      do {
        readingVersion = listVersion;
        try {
          const list = await port.list();
          // A prior activation cannot restore a disabled or deleted server.
          if (readingVersion === listVersion) adopt(list, readingVersion !== metadataOnly);
        } catch (error) {
          if (readingVersion === listVersion) { setListStale(true); setListed(true); say(words(error), true); }
        }
        // A reactivation during an old read requests exactly one fresh list.
      } while (readingVersion !== listVersion && requestedVersion === listVersion);
    } finally {
      listing = undefined;
      metadataOnly = undefined;
    }
  }

  return {
    servers, listed, statuses, notice, server, entry,
    // Keep old cards visible on read failure, but never offer those rows
    // for a new approval after a failed read or suspended discovery.
    configured: () => listed() && !listStale() ? servers() : [],
    // A native refusal can mean a changed address. Discard older in-flight
    // lists and read the local configuration without triggering status.
    recheckConfigured() {
      if (!listed()) return;
      metadataOnly = ++listVersion;
      setListStale(true);
      return refreshList();
    },
    available: () => servers().length > 0,
    upRunning: (s: string, m: string) => upping().has(upKey(s, m)),
    clearNotice: () => say(""),
    say,
    refreshList, refreshStatus, refreshAll,
    suspendDiscovery() { listVersion++; setListed(false); },
    /** Visible readers share both timers. Commands have their own lifetime. */
    watchStatus() {
      if (++readers === 1) {
        stop = clock.every(INTERVAL, refreshAll);
        stopCatalog = clock.every(CATALOG_INTERVAL, refreshCatalogs);
        void refreshList();
        for (const s of servers()) if (!entry(s.name).known) refreshStatus(s.name);
      }
      let released = false;
      return () => {
        if (released) return;
        released = true;
        if (--readers) return;
        stop?.(); stop = undefined;
        stopCatalog?.(); stopCatalog = undefined;
        for (const cancel of settling.values()) cancel();
        settling.clear();
        for (const [name, snapshot] of usage) if (!snapshot.pending) usage.delete(name);
        for (const name of queue.splice(0)) if (server(name)) setEntry(name, { ...entry(name), reading: false });
      };
    },
    /** Up detaches; its run's own outcome shows when it ends. */
    up(target: string, model: string) {
      const key = upKey(target, model);
      if (upping().has(key)) return;
      setUpping(new Set([...upping(), key]));
      say(tr("Starting %1 on %2…", model, target));
      void port.up(target, model).then((start) => {
        if (!start.started) { finishUp(target, model, start.outcome); return; }
        say(tr("Starting %1 on %2. The result will appear here when the command finishes.", model, target));
        changed(target);
        pollUp(target, model, start.id, clock.now() + start.limit_ms);
      }, (error) => finishUp(target, model, { text: { source: "Could not start %1 on %2. %3", args: [{ kind: "verbatim", value: model }, { kind: "verbatim", value: target }, { kind: "verbatim", value: words(error) }] }, error: true }));
    },
    /** Cards share the latest usage snapshot only while visible. Confirmation
     * dialogs must request their own current list through sessions(). */
    catalogSessions(target: string, at: number) {
      const previous = usage.get(target);
      if (previous && (previous.pending || at - previous.at < INTERVAL)) return previous.read;
      const read = port.sessions(target);
      const snapshot = { at, pending: true, read };
      usage.set(target, snapshot);
      const done = () => {
        snapshot.pending = false;
        if (!readers && usage.get(target) === snapshot) usage.delete(target);
      };
      void read.then(done, done);
      return read;
    },
    sessions: (target: string) => port.sessions(target),
    /** One down per model, one after the other, after the owner confirmed. */
    async down(target: string, models: string[]) {
      const failures: string[] = [];
      for (const model of models) {
        say(tr("Stopping %1 on %2…", model, target));
        try { const why = await port.down(target, model); if (why) failures.push(`${model}: ${trText(why)}`); }
        catch (error) { failures.push(`${model}: ${words(error)}`); }
        changed(target);
      }
      if (failures.length) say(tr("Stop failed on %1. %2", target, failures.join("; ")), true);
      else say(models.length === 1 ? tr("The stop command ran once on %1.", target) : tr("The stop command ran once for each of %1 models on %2.", models.length, target));
    },
    /** model-catalog/2: one confirmed variant change, then reads until it settles. */
    async variant(target: string, model: string, variant: string, restart: boolean) {
      if (!port.variant) return;
      say(restart ? tr("Restarting %1 on %2 as %3…", model, target, variant) : tr("Selecting %3 for %1 on %2…", model, target, variant));
      try {
        const why = await port.variant(target, model, variant, restart);
        if (why) say(tr("The variant of %1 on %2 did not change: %3", model, target, trText(why)), true);
        else say(restart ? tr("%1 on %2 restarts as %3; its state shows here.", model, target, variant) : tr("%1 on %2 now uses %3.", model, target, variant));
      } catch (error) { say(tr("The variant of %1 on %2 did not change: %3", model, target, words(error)), true); }
      changed(target);
      settle(target);
    },
    logs: (target: string, model: string) => port.logs(target, model),
    async save(form: ModelServerForm) {
      const list = await port.save(form);
      listVersion++;
      if (reading.has(form.name)) invalidated.add(form.name);
      setStatuses(Object.fromEntries(Object.entries(statuses()).filter(([name]) => name !== form.was && name !== form.name)));
      adopt(list);
      return list;
    },
    async remove(name: string) { const list = await port.remove(name); listVersion++; adopt(list); return list; },
    test: (form: ModelServerForm, what: "api" | "status") => port.test(form, what),
    testLogs: (form: ModelServerForm, model: string) => port.testLogs(form, model),
    async startSession(agent: string, folder: string, tag: string, target: string, model: string) {
      say(tr("Starting %1 on %2 with %3…", model, target, agent));
      try { await port.session(agent, folder, tag, target, model); }
      catch (error) { say(words(error), true); }
    },
  };
}
export type ModelServers = ReturnType<typeof createModelServers>;

/** A status read that never answered. */
function failedStatus(why: string): ModelServerStatus {
  const verbatim = (value: string): Text => ({ source: "%1", args: [{ kind: "verbatim", value }] });
  return {
    error: "failed", detail: why, error_label: { source: "Not read" },
    problem: { source: "%1. Zerus tries again only when you ask.", args: [{ kind: "text", value: verbatim(why) }] },
    source: "", models: [], free: -1, total: -1, memory: { source: "" }, low: false, used: 0, raw: [], running: 0, active: [],
  };
}

export const modelServers = createModelServers({
  list: modelServersList, status: modelServerStatus, up: modelServerUp, upResult: modelServerUpResult, sessions: modelServerSessions,
  down: modelServerDown, variant: modelServerVariant, logs: modelServerLogs, save: modelServerSave, remove: modelServerDelete, test: modelServerTest,
  testLogs: modelServerTestLogs, session: modelServerSession,
});
