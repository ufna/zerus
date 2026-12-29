import type { Category, SearchScope } from "./searchScope";
import { speedMatches } from "../ui/sessions/speed";
import { batch, createSignal } from "solid-js";
import type { Session } from "../ui/sessions/types";
import type { ActivityEvent, ViewRow } from "../types";
import { tr, trNoop, type TranslationArgument } from "../i18n";

export const SEARCH_DELAY = 350;
const LOCAL_SEARCH_DELAY = 150;
export const SEARCH_HOSTS = 32;
export const SEARCH_HITS = 200;
export const SEARCH_ROWS = 500;
export interface SearchNeighbour { mine: boolean; at?: number; text: string }
export interface SearchContext { before: SearchNeighbour[]; after: SearchNeighbour[] }
export interface SearchHit {
  name: string; run_id: string; conversation_id: string; archive_id: string; message_id: string;
  at: number; role: string; category?: Category; snippet: string; event: ActivityEvent; content_truncated: boolean;
  session: ViewRow | null; group: string; context?: SearchContext;
}
export interface SearchReply { query: string; results: SearchHit[]; truncated: boolean; unavailable_sessions: number; contents_unavailable?: boolean;
  search_notice?: "index_unavailable" | "at_capacity" | "indexing" | "partial";
}
function coverageNotice(reply: SearchReply): string {
  switch (reply.search_notice) {
    case "index_unavailable": return tr("search index unavailable");
    case "at_capacity": return tr("search index at capacity");
    case "indexing": return tr("History index incomplete");
    case "partial": return tr("some history unavailable");
    default: return "contents unavailable";
  }
}
export interface SearchHost { computer: string; machine: string; online: boolean }
export interface FoundHit { computer: string; machine: string; hit: SearchHit }
export interface SearchPort {
  read(computer: string, query: string, generation: number, scope: SearchScope | undefined,
    preview: (reply: SearchReply) => void): Promise<SearchReply>;
  cancel(through: number): void;
  later?(run: () => void, ms: number): () => void;
  firstGeneration?: number;
}

/** One query, one bounded result window. Old jobs still consume their lane
 * until they settle, so fast typing never grows concurrent CLI reads. */
export function createContentSearch(port: SearchPort) {
  const [hits, setHits] = createSignal<FoundHit[]>([]);
  const [errors, setErrors] = createSignal<string[]>([]);
  const [busy, setBusy] = createSignal(false);
  const [limited, setLimited] = createSignal(false);
  const [unavailable, setUnavailable] = createSignal(0);
  const later = port.later ?? ((run, ms) => { const timer = setTimeout(run, ms); return () => clearTimeout(timer); });
  let scope: SearchScope | undefined;
  let generation = port.firstGeneration ?? Date.now();
  let key = "", query = "", hosts: SearchHost[] = [], active = false;
  let queue: SearchHost[] = [];
  const running = new Set<string>();
  let current = 0;
  let timer: (() => void) | undefined, localTimer: (() => void) | undefined;
  function clearTimers() {
    localTimer?.(); localTimer = undefined;
    timer?.(); timer = undefined;
  }
  let preparationRefreshes = 1, partialZero = false;
  const updateBusy = () => setBusy(!!localTimer || !!timer || queue.length > 0 || current > 0);
  function drain() {
    while (running.size < 4 && queue.length) {
      // The native permit is exclusive per computer until the cancelled
      // child exits. Other computers can still use the remaining lanes.
      const index = queue.findIndex((host) => !running.has(host.computer));
      if (index < 0) break;
      const host = queue.splice(index, 1)[0], token = generation, text = query, request = scope;
      running.add(host.computer); current++;
      // The final reply already merges verified index hits with fresh
      // history. Replace only this computer's preview at the same position.
      let settled = false;
      const publish = (reply: SearchReply, final: boolean) => {
        const old = hits();
        const slot = old.findIndex((hit) => hit.computer === host.computer);
        const kept = slot < 0 ? old.slice() : old.filter((hit) => hit.computer !== host.computer);
        const room = SEARCH_HITS - kept.length;
        if (final && reply.results.length > room) setLimited(true);
        kept.splice(slot < 0 ? kept.length : slot, 0,
          ...reply.results.slice(0, room).map((hit) => ({ computer: host.computer, machine: host.machine, hit })));
        setHits(kept);
      };
      const preview = (reply: SearchReply) => {
        if (!settled && token === generation && reply.query === query) publish(reply, false);
      };
      void Promise.resolve().then(() => port.read(host.computer, text, token, request, preview)).then((reply) => {
        settled = true;
        if (token !== generation || reply.query !== query) return;
        if (reply.truncated && !reply.results.length && (reply.contents_unavailable || reply.unavailable_sessions)) partialZero = true;
        batch(() => {
          setLimited((old) => old || reply.truncated);
          setUnavailable((old) => Math.min(1_000_000, old + reply.unavailable_sessions));
          if (reply.contents_unavailable || reply.unavailable_sessions) setErrors((old) => [...old, `${host.machine}: ${coverageNotice(reply)}`].slice(0, SEARCH_HOSTS));
          publish(reply, true);
        });
      }).catch((error) => {
        settled = true;
        if (token !== generation) return;
        if (String(error) === "superseded") {
          setHits((old) => old.filter((hit) => hit.computer !== host.computer));
          return;
        }
        setLimited(true);
        setErrors((old) => [...old, `${host.machine}: ${String(error).slice(0, 240)}`].slice(0, SEARCH_HOSTS));
      }).finally(() => { running.delete(host.computer); if (token === generation) current--; drain(); updateBusy(); });
    }
    if (active && !localTimer && !timer && !queue.length && !current && !hits().length && partialZero && preparationRefreshes > 0) {
      partialZero = false; const token = generation;
      timer = later(() => {
        if (token !== generation) return;
        timer = undefined; const remaining = preparationRefreshes - 1;
        configure(query, hosts, active, true, scope); preparationRefreshes = remaining;
      }, 500);
    }
    updateBusy();
  }
  function configure(nextQuery: string, nextHosts: SearchHost[], nextActive: boolean, force = false, nextScope?: SearchScope) {
    const signature = JSON.stringify([nextQuery.trim(), nextHosts, nextActive, nextScope]);
    if (key === signature && !force) return;
    scope = nextScope; key = signature; port.cancel(generation++); clearTimers();
    query = nextQuery.trim(); hosts = nextHosts.slice(0, SEARCH_HOSTS); active = nextActive;
    queue = []; current = 0; partialZero = false; preparationRefreshes = 1;
    batch(() => { setHits([]); setErrors([]); setUnavailable(0); setLimited(nextHosts.length > SEARCH_HOSTS); setBusy(false); });
    if (!active || [...query].length < 2) return;
    if ([...query].length > 256 || /\p{Cc}/u.test(query)) { setErrors([tr("Search requires 2..256 printable characters.")]); return; }
    setErrors(hosts.filter((h) => !h.online).map((h) => `${h.machine}: machine offline; contents unavailable`));
    // Give this computer a head start without sending more SSH probes while
    // typing. Both timers feed the same lanes, even across cancellation.
    const local = hosts.find((h) => h.online && h.computer === "");
    const remote = hosts.filter((h) => h.online && h.computer !== "");
    if (local) localTimer = later(() => {
      localTimer = undefined;
      queue.push(local); drain();
    }, LOCAL_SEARCH_DELAY);
    if (remote.length) timer = later(() => {
      timer = undefined;
      queue.push(...remote); drain();
    }, SEARCH_DELAY);
    updateBusy();
  }
  return { hits, errors, busy, limited, unavailable, configure,
    refresh: () => configure(query, hosts, active, true, scope),
    dispose: () => { active = false; partialZero = false; preparationRefreshes = 0; clearTimers(); queue = []; current = 0; setBusy(false); setHits([]); port.cancel(generation++); },
  };
}

export function identityMatches(row: Session | undefined, hit: FoundHit["hit"]): row is Session {
  return !!row && row.name === hit.name && (!hit.run_id || row.runId === hit.run_id)
    && (!hit.conversation_id || row.conversationId === hit.conversation_id) && (row.archiveId ?? "") === hit.archive_id;
}
export function metadataMatches(row: Session, query: string): boolean {
  const needle = query.toLowerCase();
  return speedMatches(row.speed, needle) || [row.name, row.title, row.machine, row.model, row.effort, row.cwdPath, row.branch, row.worktree,
    row.conversationId, row.runId, row.archiveId, ...(row.subagents ?? []).flatMap((s) => [s.id, s.conversationId])]
    .some((text) => text?.toLowerCase().includes(needle));
}

/**
 * The first identity of `row` that contains `query`, as "Label: ID", in Qt's
 * order (SessionSearch.cpp:239-268): session, run and archive IDs, then each
 * child's agent ID and its own conversation ID. Undefined when only other
 * metadata matched.
 */
export function matchedIdentity(row: Session, query: string): string | undefined {
  const needle = query.toLowerCase();
  const ids: [string | undefined, string][] = [
    [row.conversationId, trNoop("Session ID")], [row.runId, trNoop("Run ID")], [row.archiveId, trNoop("Archive ID")],
    ...(row.subagents ?? []).flatMap((s): [string | undefined, string][] => [[s.id, trNoop("Agent ID")], [s.conversationId, trNoop("Child session ID")]]),
  ];
  const found = ids.find(([id]) => !!id && id.toLowerCase().includes(needle));
  return found ? `${tr(found[1])}: ${found[0]}` : undefined;
}

/** At most this many message rows per session (zerus-5wmh.13.17.1). */
export const SESSION_MESSAGES = 20;

/**
 * One row per matching message (SessionSearch.cpp:276-282, zerus-5wmh.13.17.1).
 * A session's rows stay together: its metadata row when its metadata or IDs
 * matched, then its message rows newest first, at most `perSession`; sessions
 * keep the order they were first seen in, so a later host reply only adds
 * rows to its sessions' groups and every row keeps its id. A message listed
 * twice shows once, and a session's message rows carry its matched identity
 * for their tooltip. `limited` says a cap left rows out.
 */
export function searchRows<T extends { id: string; session: Session; found?: FoundHit; matched?: string }>(
  entries: readonly T[], caps: { rows: number; perSession: number } = { rows: SEARCH_ROWS, perSession: SESSION_MESSAGES },
): { rows: T[]; limited: boolean } {
  const groups = new Map<string, { metadata?: T; messages: T[]; ids: Set<string> }>();
  for (const entry of entries) {
    let group = groups.get(entry.session.key);
    if (!group) { group = { messages: [], ids: new Set() }; groups.set(entry.session.key, group); }
    if (!entry.found) { group.metadata ??= entry; continue; }
    if (group.ids.has(entry.id)) continue;
    group.ids.add(entry.id);
    group.messages.push(entry);
  }
  const rows: T[] = [];
  let limited = false;
  for (const group of groups.values()) {
    const messages = [...group.messages].sort((a, b) => b.found!.hit.at - a.found!.hit.at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    if (messages.length > caps.perSession) { limited = true; messages.length = caps.perSession; }
    const matched = group.metadata?.matched;
    for (const row of [...(group.metadata ? [group.metadata] : []), ...messages.map((m) => (matched && !m.matched ? { ...m, matched } : m))]) {
      if (rows.length >= caps.rows) return { rows, limited: true };
      rows.push(row);
    }
  }
  return { rows, limited };
}
/**
 * A result row's tooltip, as Qt's (SessionSearch.cpp:257-262): the session's
 * name, title and machine, its IDs, the identity that matched when not
 * already listed, and the message excerpt.
 */
export function searchTooltip(item: { session: Session; found?: FoundHit; matched?: string }): string {
  const s = item.session;
  const lines = [s.name, s.title !== s.name ? s.title : "", s.machine,
    s.conversationId ? tr("Session ID: %1", s.conversationId) : "", s.runId ? tr("Run ID: %1", s.runId) : "",
    s.archiveId ? tr("Archive ID: %1", s.archiveId) : ""].filter(Boolean);
  if (item.matched && !lines.includes(item.matched)) lines.push(item.matched);
  if (item.found?.hit.snippet) lines.push(item.found.hit.snippet);
  return lines.join("\n");
}
type Translate = (source: string, ...args: TranslationArgument[]) => string;
const MESSAGES = trNoop("%n message(s)"), SESSIONS = trNoop("%n session(s)"), CREATIONS = trNoop("%n creation(s)");

/** One count in the interface language with its plural form; English keeps "1 message" and "2 messages". */
function counted(translate: Translate, count: number, plural: string, one: string, many: string): string {
  const text = translate(plural, count);
  return text === plural.replace("%n", String(count)) ? `${count} ${count === 1 ? one : many}` : text;
}

/** "3 messages, 2 sessions" and, when any match, "1 creation"; each count translated with its plural form (zerus-5wmh.13.17.3.1). */
export function searchCount(messages: number, sessions: number, creations = 0, translate: Translate = tr): string {
  const parts = [counted(translate, messages, MESSAGES, "message", "messages"), counted(translate, sessions, SESSIONS, "session", "sessions")];
  if (creations) parts.push(counted(translate, creations, CREATIONS, "creation", "creations"));
  return parts.join(", ");
}
