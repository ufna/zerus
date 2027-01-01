import { keepTail, type RevealTail } from "./reveal-tail";
import { speedMatches } from "./speed";
import { terminalHidden, terminalVisibility } from "../../store/discovered";
import { countBlocks, countRow } from "../../store/countBlocks";
import { appendFlatCards, addHeader, projectHeader, groupRows, type Row, type ListInput } from "./group-rows";
import { trackSessionMembership } from "../../extensions/sessionGroups";
import { groupProjects } from "./session-groups";
export { groupRows, withContainers, endedParent, type Row, type ListInput, type Container } from "./group-rows";
import { mapArray, createMemo, createSignal, untrack } from "solid-js";
import { archive, archiveRows, fleet } from "../../store/archive";
import { catalog, catalogFilling, computerConnected, computerFresh, hasDraftKey, localCatalogDelayed, lookupParent, orderedRows } from "../../store/catalog";
import { machineCards } from "../../store/machines";
import { archiveMachineChoices, archiveProjectChoices } from "./archive-filters";
import { createMembershipReader, defaultProject, grouping, groups } from "../../store/organization";
import { backgroundSession, stateFilter, listedByFilter, orderedRowBlocks, type StateFilter, search,machineFilter, projectFilter, accountFilter, speedFilter, folderFilter, expandedChildren, compactRows, compactSection, selected, selectedKey, subagentOpen } from "../../store/ui";
import { teamCollapsed, teamExpanded } from "../../store/teamCollapse";
import { favorite } from "../../store/favorites";
import { compileScopes, scopeCounts } from "./scope-filters";
import { launchPlacement, needsCreationPlacement, withCreations } from "../../store/creations";
import { countedAttention, countedHeaderAttention, isWorking } from "../../store/attention";
import { followedFor } from "../../store/actions";
import { flag } from "../../store/settings";
import { rosterFor } from "./subagents";
import type { Session } from "./types";

export { rowHeight, ROW_HEIGHT } from "./list-layout";

export function sessionMatchesSearch(s: Session, q: string): boolean {
  if (!q) return true;
  const needle = q.toLowerCase();
  return speedMatches(s.speed, needle) || s.name.toLowerCase().includes(needle) || s.title.toLowerCase().includes(needle) || s.summary.toLowerCase().includes(needle)
    || s.machine.toLowerCase().includes(needle) || (s.branch ?? "").toLowerCase().includes(needle);
}

/**
 * Each project's rows in list order: by rank, ties in arrival order (the
 * sort is stable); a row without an assignment is in `fallback`. It reads
 * only row ids and assignments, so a status upsert does not run it again.
 */
export function groupMembers(order: readonly string[], rows: Record<string, Session>,
                             assigned: Record<string, { group: string; rank: number } | undefined>, fallback: string,
                             reuse?: { previous: Map<string, Session[]>; affected: Set<string> }): Map<string, Session[]> {
  const map = new Map<string, Session[]>();
  const lastRank = new Map<string, number>();
  const unsorted = new Set<string>();
  const rank = (key: string) => assigned[key]?.rank ?? Number.MAX_SAFE_INTEGER;
  for (const id of order) {
    const a = assigned[id];
    const group = a?.group ?? fallback;
    // Preserve first-seen project order, including a move of the first
    // arrival. Unaffected groups need no proxy lookups or rank comparisons.
    if (reuse && !reuse.affected.has(group)) {
      if (!map.has(group) && reuse.previous.has(group)) map.set(group, reuse.previous.get(group)!);
      continue;
    }
    const s = rows[id];
    if (!s || terminalHidden(s)) continue;
    const value = a?.rank ?? Number.MAX_SAFE_INTEGER;
    if (value < (lastRank.get(group) ?? -Infinity)) unsorted.add(group);
    lastRank.set(group, value);
    const list = map.get(group);
    if (list) list.push(s);
    else map.set(group, [s]);
  }
  for (const group of unsorted) map.get(group)!.sort((x, y) => rank(x.key) - rank(y.key));
  return map;
}

/** The window's online state of a row (Qt's `entry.online`). */
const online = (s: Session) => computerFresh(s.computer);
function listedProject(key: string) {
  const target = launchPlacement();
  return target?.key === key ? target.group : groups[key]?.group;
}
const projectOf = (s: Session) => (s as { group?: string }).group ?? listedProject(s.key) ?? defaultProject();
const scopes = () => ({ machines: machineFilter(), projects: projectFilter(), accounts: accountFilter(), speed: speedFilter(), folder: folderFilter() });
const scoped = createMemo(() => compileScopes(scopes()));

/** Both inputs are ranked. Move runs of existing rows together so that
 * filling a gap near the front does not read every later proxy's rank.
 * The upper bound keeps earlier arrivals first at equal ranks. */
export function mergeRankedPage<T>(old: readonly T[], added: readonly T[], rank: (row: T) => number) {
  const joined = old.concat(added);
  let end = old.length;
  if (!end || !added.length) return joined;
  let last = rank(old[end - 1]);
  if (last <= rank(added[0])) return joined;
  for (let j = added.length - 1; j >= 0; j--) {
    const position = rank(added[j]);
    if (end && last > position) {
      let hi = end - 1;
      let lo = hi && rank(old[hi - 1]) <= position ? hi : 0;
      while (lo < hi) {
        const mid = Math.floor((lo + hi) / 2);
        if (rank(old[mid]) <= position) lo = mid + 1;
        else hi = mid;
      }
      joined.copyWithin(lo + j + 1, lo, end);
      end = lo;
      if (end) last = rank(old[end - 1]);
    }
    joined[end + j] = added[j];
  }
  return joined;
}

// A row shown before its placement arrived can acquire a rank alongside
// a new page. Check its proxy in the destination project, then search the
// still sorted remainder. Equal ranks need the original arrival order.
export function rerankOne<T>(rows: T[], row: T, rank: (row: T) => number) {
  const at = rows.indexOf(row);
  if (at < 0) return;
  const value = rank(row);
  let lo = 0, hi = rows.length - 1;
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2);
    const other = rank(rows[mid < at ? mid : mid + 1]);
    if (other === value) return;
    if (other < value) lo = mid + 1;
    else hi = mid;
  }
  if (lo === at) return rows;
  const result = rows.slice();
  if (lo < at) result.copyWithin(lo + 1, lo, at);
  else result.copyWithin(at, at + 1, lo + 1);
  result[lo] = row;
  return result;
}

/** The list's rows by project, from the row ids and the assignments only. */
const readMembership = createMembershipReader();
let lastVisibility = 0;
export const membersByGroup = createMemo<Map<string, Session[]>>(previous => {
  const membership = readMembership();
  const { order, fallback, assigned } = membership;
  const reset = terminalVisibility() !== lastVisibility;
  lastVisibility = terminalVisibility();
  const affected = reset ? undefined : membership.affected;
  return untrack(() => {
    const rank = (s: Session) => assigned[s.key]?.rank ?? Number.MAX_SAFE_INTEGER;
    let from = reset ? 0 : membership.from;
    let result: Map<string, Session[]> | undefined;
    if (!reset && membership.single) {
      const { id, from: start } = membership.single;
      const group = assigned[id]?.group ?? fallback;
      const old = previous.get(group), row = catalog.rows[id];
      const sorted = old && row && !terminalHidden(row) && rerankOne(old, row, rank);
      if (sorted) {
        from = start;
        result = new Map(previous).set(group, sorted);
      }
    }
    const page = groupMembers(from ? order.slice(from) : order, catalog.rows, assigned, fallback,
      affected ? { previous, affected } : undefined);
    if (!from) {
      // Moves, removals and coalesced pages still use the canonical sort.
      // Keep computations for every project with the same ordered proxies.
      for (const [id, rows] of page) {
        const old = previous.get(id);
        if (old !== rows && old?.length === rows.length && rows.every((row, i) => row === old[i])) page.set(id, old);
      }
      return page;
    }
    result ??= new Map(previous);
    for (const [id, added] of page) {
      const old = result.get(id);
      result.set(id, old ? mergeRankedPage(old, added, rank) : added);
    }
    return result;
  });
}, new Map());

// Keep the live row in the placeholder's slot for the first reveal. Only
// the two displayed projects change. Native assignments, incremental rank
// tracking and actions on project members still use the real membership.
const listedMembers = createMemo(() => {
  const members = membersByGroup();
  const target = launchPlacement();
  if (!target) return members;
  const fallback = defaultProject();
  const source = members.get(fallback);
  const session = catalog.rows[target.key];
  if (!source || !session || !source.includes(session)) return members;
  const result = new Map(members);
  if (source.length === 1) result.delete(fallback);
  else result.set(fallback, source.filter(row => row !== session));
  result.set(target.group, [...(members.get(target.group) ?? []), session]);
  return result;
});

// Key Solid's owned computations by stable project membership. mapArray
// disposes subscriptions as soon as a project disappears or changes.
type ProjectBlock = { id: string; rows: Session[] };
type ProjectRows = { rows: Session[]; blocks: ProjectBlock[] };

// A ranked page can fill several gaps in an already displayed project.
// Match intact runs by their first proxy, then verify every member. Keep
// the block object too: it owns the mapArray counters and card layout.
function rankedBlocks(id: string, rows: Session[], old: ProjectBlock[] = []) {
  const blocks: ProjectBlock[] = [];
  const minimum = 16, maximum = 256;
  let start = 0;
  const fill = (end: number) => {
    while (start < end) {
      const next = Math.min(end, start + maximum);
      blocks.push({ id, rows: rows.slice(start, next) });
      start = next;
    }
  };
  const fits = (block: ProjectBlock, at: number) =>
    (block.rows.length >= minimum || at + block.rows.length === rows.length)
    && block.rows.every((row, i) => row === rows[at + i]);
  // Ordinary appends need neither an index nor a scan for shifted runs.
  for (const block of old) {
    if (!fits(block, start)) break;
    blocks.push(block);
    start += block.rows.length;
  }
  if (blocks.length < old.length && start < rows.length) {
    const anchors = new Map<Session, ProjectBlock>();
    for (let i = blocks.length; i < old.length; i++) anchors.set(old[i].rows[0], old[i]);
    for (let at = start; at < rows.length;) {
      const block = anchors.get(rows[at]);
      if (!block || !fits(block, at)) { at++; continue; }
      fill(at);
      blocks.push(block);
      at += block.rows.length;
      start = at;
    }
  }
  fill(rows.length);
  return blocks;
}

const projectRows = createMemo<Map<string, ProjectRows>>(previous => {
  const next = new Map<string, ProjectRows>();
  for (const [id, rows] of listedMembers()) {
    const old = previous.get(id);
    if (old?.rows === rows) next.set(id, old);
    else next.set(id, { rows, blocks: rankedBlocks(id, rows, old?.blocks) });
  }
  return next;
}, new Map());


/**
 * A live row of state tab `f` before the text search: the one rule the list and
 * every tab count share (zerus-sa9qn.18), so each tab lists exactly what its
 * count counts. The machine scope is part of `scoped`.
 */
export const inStateTab = (s: Session, f: StateFilter) => listedByFilter(s, f) && scoped()(s, projectOf(s));

/** Whether the filters list an owner once its collapsed project is revealed. */
export function listedSessionIgnoringCollapse(id: string): boolean {
  if (stateFilter() === "archived") return false;
  const s = catalog.rows[id];
  return !!s && listedByFilter(s, stateFilter()) && sessionMatchesSearch(s, search().trim())
    && compileScopes(scopes())(s, listedProject(id) ?? defaultProject());
}

/**
 * Each listed row by its computer's machine UUID and durable session ID, and
 * by conversation for a parent an older hgs listed without one (spec 1.4).
 * Rebuilt with the catalog in one pass; names never match.
 */
export function parentIndex(rows: Iterable<Session>, machineOf: (computer: string) => string | undefined) {
  const bySession = new Map<string, string>(), byConversation = new Map<string, Session>();
  for (const s of rows) {
    const machine = machineOf(s.computer);
    if (!machine) continue;
    if (s.sessionId) bySession.set(`${machine}\n${s.sessionId}`, s.key);
    if (s.conversationId) byConversation.set(`${machine}\n${s.conversationId}`, s);
  }
  return (s: Session): string | undefined => {
    const p = s.parent;
    if (!p) return undefined;
    const found = p.session_id ? bySession.get(`${p.machine}\n${p.session_id}`) : undefined;
    if (found) return found;
    const old = p.conversation_id ? byConversation.get(`${p.machine}\n${p.conversation_id}`) : undefined;
    // An identified link only falls back to a parent row that lists no session ID.
    return old && (!p.session_id || !old.sessionId) ? old.key : undefined;
  };
}
const otherScopes = createMemo(() => ({
  machines: machineFilter(), projects: [], accounts: accountFilter(), speed: speedFilter(), folder: folderFilter(),
}));
const matchesOtherScopes = createMemo(() => compileScopes(otherScopes()));

// Header and footer include different attention signals. Tabs also have
// their own machine/account/folder scope. Read the row once, retaining
// the three rules and the distinction between connected and fresh.
function measureSessions(rows: readonly Session[]) {
  const header = { attention: 0, unread: 0, working: 0 };
  const inScope = matchesOtherScopes();
  let parents = 0, rosters = 0, shownAttention = 0;
  let all = 0, active = 0, attention = 0, working = 0, paused = 0, background = 0;
  // Keep the local freshness adjustment additive. Reading the service
  // flag here would subscribe every eight-row counter to the end of a walk.
  let localHeaderWorking = 0, localHeaderAttention = 0, localShownAttention = 0;
  let localWorking = 0, localBackground = 0;
  for (const row of rows) {
    const s = countRow(row), connected = computerConnected(s.computer);
    const local = connected && s.computer === "";
    const workingNow = isWorking(s, connected);
    const before = header.attention;
    addHeader(header, s, connected, connected);
    if (local && workingNow) localHeaderWorking++;
    if (local && header.attention !== before && !countedHeaderAttention(s, false)) localHeaderAttention++;
    if (s.parent) parents++;
    // countRow tracks top-level changes. Also track the array length
    // when reconcile updates an existing roster in place.
    if (s.subagents && row.subagents?.length) rosters++;
    if (countedAttention(s, connected)) {
      shownAttention++;
      if (local && !countedAttention(s, false)) localShownAttention++;
    }
    if (!inScope(s, "")) continue;
    all++;
    if (listedByFilter(s, "active", connected)) active++;
    if (listedByFilter(s, "attention", connected)) attention++;
    if (workingNow) {
      working++;
      if (local) localWorking++;
    }
    if (listedByFilter(s, "paused")) paused++;
    if (connected && backgroundSession(s)) {
      background++;
      if (local) localBackground++;
    }
  }
  return { parents, rosters, shownAttention, shown: rows.length, unread: header.unread,
    localHeaderWorking, localHeaderAttention, localShownAttention, localWorking, localBackground,
    headerAttention: header.attention, headerWorking: header.working, all, active, attention, working, paused, background };
}

// A growing tail belongs to its own project. Keep the project's owner
// and completed blocks, even when every project gains a row on one tick.
function projectView(id: string) {
  const inputs = createMemo(() => projectRows().get(id)?.blocks ?? []);
  const blocks = createMemo(mapArray(inputs, ({ rows }) => ({
    totals: countBlocks(rows, measureSessions, 8), choices: choiceBlocks(id, rows),
  })));
  const measured = createMemo(() => {
    const parts = blocks();
    if (parts.length === 1) return parts[0].totals();
    const total = measureSessions([]);
    const fields = Object.keys(total) as (keyof typeof total)[];
    for (const part of parts) {
      const values = part.totals();
      for (const key of fields) total[key] += values[key];
    }
    return total;
  });
  const totals = createMemo(() => {
    const t = measured();
    if (!(t.localHeaderWorking || t.localHeaderAttention || t.localShownAttention) || !localCatalogDelayed("")) return t;
    return { ...t, headerWorking: t.headerWorking - t.localHeaderWorking,
      headerAttention: t.headerAttention - t.localHeaderAttention, shownAttention: t.shownAttention - t.localShownAttention,
      working: t.working - t.localWorking, background: t.background - t.localBackground };
  });
  // Pages usually touch just a few projects. Keep the reduction under
  // the project owner so unchanged blocks stay out of the global pass.
  const choices = createMemo(() => {
    const parts = blocks();
    if (parts.length === 1 && parts[0].choices.length === 1) return parts[0].choices[0]();
    const total = emptyChoices();
    for (const block of parts) {
      for (const read of block.choices) addChoices(total, id, read());
    }
    return total;
  });
  return { id, inputs, choices, totals, parents: createMemo(() => totals().parents > 0),
    flat: createMemo(() => !totals().parents && !totals().rosters) };
}
const projectIds = createMemo(() => Array.from(projectRows().keys()), undefined, {
  equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]),
});
const perProject = createMemo(mapArray(projectIds, projectView));
const relations = createMemo(() => new Map(perProject().map(view => [view.id, view])));
const allFlat = createMemo(() => perProject().every(group => group.flat()));
export const hasParents = createMemo(() => perProject().some(group => group.parents()));
/** A listed row's parent key: set only when its parent row is listed too (a child session). */
export const parentKeyOf = createMemo(() => lookupParent(hasParents(), computer => machineCards[computer]?.machine_id));

export const [hiddenFormerParentKey, setHiddenFormerParentKey] = createSignal<string>();

// Selecting an ordinary card changes focus only. The structural list
// needs the selection when it can reveal a child or replace its roster.
const rosterSelection = createMemo(() => {
  const key = selectedKey();
  const row = key && catalog.rows[key];
  if (!row) return undefined;
  // An empty inspection map is common. Keep it out of the structural
  // list unless it can override a nonempty catalog roster.
  return subagentOpen() || row.subagents?.length || rosterFor(row, followedFor(key).value).length
    ? key : undefined;
});

// A draft, a pending send and a running turn can all describe the same
// visible card. Keep structural layout subscribed to membership alone.
// Card contents and counters still read the live session proxies.
function visibleBlock(rows: Session[], visible: (s: Session) => boolean) {
  return createMemo(() => rows.filter(visible), undefined, {
    equals: (a, b) => a.length === b.length && a.every((row, i) => row === b[i]),
  });
}

// A shared list or a parent tree must keep hidden members for grouping.
// Resolve its visibility in bounded blocks before traversing the tree.
function blockVisibility(blocks: () => Session[][], visible: (s: Session) => boolean) {
  const parts = createMemo(mapArray(blocks, rows => visibleBlock(rows, visible)));
  const shown = createMemo(() => new Set(parts().flatMap(part => part())));
  return (s: Session) => shown().has(s);
}

// Membership depends on the roster and session identities, never on a search keystroke.
const memberships = trackSessionMembership(orderedRows, s => machineCards[s.computer]?.machine_id);

// A sync notice can resend every header alongside an ordinary page.
// Only the ordered project layout owns the card blocks. Commands and
// sync indicators keep reading the current organization state directly.
const listGrouping = createMemo(grouping, undefined, {
  equals: (a, b) => a.loaded === b.loaded && a.default_project === b.default_project &&
    a.headers.length === b.headers.length && a.headers.every((h, i) => {
      const next = b.headers[i];
      return h.id === next.id && h.name === next.name && h.color === next.color && h.palette === next.palette &&
        h.collapsed === next.collapsed && h.accessible === next.accessible && h.is_default === next.is_default;
    }),
});

/** The live list's inputs: the filters, grouping and row state the list reads. */
function listScope(byProject = false) {
  const f = stateFilter();
  const rosterKey = rosterSelection();
  const q = search().trim();
  const hosts = machineFilter();
  const sessionGroups = memberships();
  // Group placement can depend on the project selection. Ordinary groups
  // are independent and can be filtered after their cards have been built.
  const layout = listGrouping();
  const headings = layout.loaded && layout.headers.length > 1;
  // Before organization arrives, or with only one project, groupRows
  // follows membership order and ignores collapse. Ordinary cards can
  // still reuse the completed blocks as the next page arrives.
  const independent = byProject && (headings
    ? !Array.from(sessionGroups.values()).some(m => m.placement === "collect")
    : !sessionGroups.size && !rosterKey && allFlat());
  const projects = independent ? [] : projectFilter();
  const matches = compileScopes({ machines: hosts, projects, accounts: accountFilter(), speed: speedFilter(), folder: folderFilter() });
  const matchesRow = (s: Session) => listedByFilter(s, f) && matches(s, projects.length ? projectOf(s) : "") && sessionMatchesSearch(s, q);
  const visible = byProject && !independent && (f === "active" || f === "background") ? blockVisibility(orderedRowBlocks, matchesRow) : matchesRow;
  return {
    independent, headings, sessionGroups, grouping: layout, members: independent ? new Map<string, Session[]>() : groupProjects(listedMembers(), sessionGroups, visible, projects),
    visible, online, projects,
    connected: (s: Session) => computerConnected(s.computer),
    expanded: (k: string) => !!expandedChildren[k], compact: (k: string) => !!compactRows[k], filter: f, hosts, query: q,
    accounts: accountFilter(), speed: speedFilter(), folder: folderFilter(),
    includeCompleted: flag("workspace/showCompletedSubagents"),
    selected: rosterKey ? { key: rosterKey, subagent: subagentOpen(), conversation: selected()?.conversationId } : undefined,
    roster: (s: Session) => s.key === rosterKey ? rosterFor(s, followedFor(s.key).value) : s.subagents ?? [],
    childDraft: (s: Session, child: { id: string }) => hasDraftKey(`${s.computer}\n${s.name}\n${s.conversationId ?? ""}\n${child.id}`),
    parentKey: independent ? undefined : parentKeyOf(), projectOf: listedProject, teamCollapsed, teamExpanded, favorite,
    containers: true, hiddenFormerParentKey: hiddenFormerParentKey(), machineOf: (s: Session) => machineCards[s.computer]?.machine_id,
  };
}

// Compact height is independent of membership, tree order and counters.
// Keep its measured blocks small even for a single very large project.
function listSection(build: () => Row[]) {
  const rows = createMemo(build);
  const blocks = createMemo(() => {
    const all = rows(), parts = [];
    for (let start = 0; start < all.length; start += 256) {
      const part = all.length <= 256 ? all : all.slice(start, start + 256);
      parts.push(createMemo(() => {
        const compact = compactSection();
        let changed: Row[] | undefined;
        for (let i = 0; i < part.length; i++) {
          const row = part[i];
          if (row.type === "card" && compact(row.id)) {
            changed ??= part.slice();
            changed[i] = { ...row, compactRow: true };
          }
        }
        return changed ?? part;
      }));
    }
    return parts;
  });
  const summary = createMemo(() => countBlocks(rows(), part => summarize(part, online)));
  return { parts: () => blocks().map(part => part()), summary };
}

type ProjectInput = ListInput & ReturnType<typeof listScope>;
function showAll(input: ProjectInput) {
  return input.filter === "all" && !input.query && !input.hosts.length && !input.accounts.length && !input.speed
    && !input.folder && (!input.headings || !input.grouping.headers[0].collapsed);
}

// Flat projects have no cross-block parent or team placement. Apply the
// normal visibility, collapse and favorite rules to each stable block.
// Combine the per-block headers into the one project header. Even a block
// with no visible cards still contributes to its counters.
function flatSection(view: ReturnType<typeof projectView>, input: ProjectInput,
                     tree?: { tail: () => ProjectBlock[]; parts: () => Row[][] }) {
  const { inputs: blocks, totals } = view;
  const header = input.headings ? input.grouping.headers[0] : undefined;
  const counts = () => {
    const c = totals();
    return { attention: c.headerAttention, unread: c.unread, working: c.headerWorking };
  };
  if (showAll(input)) {
    // All members are shown. The same totals cover the footer and
    // header. A height preference only changes this block's layout.
    const tail = tree?.tail ?? blocks;
    const cards = createMemo(mapArray(tail, ({ rows }) => createMemo(() => {
      const out: Row[] = [];
      appendFlatCards(out, rows, { compact: compactSection() }, false);
      return out;
    })));
    const heading = createMemo(() => header ? [projectHeader(header, blocks().reduce((n, b) => n + b.rows.length, 0), counts)] : []);
    const summary = createMemo(() => {
      const c = totals();
      return { shown: c.shown, attention: c.shownAttention, working: c.headerWorking };
    });
    return { parts: () => [heading(), ...(tree?.parts() ?? []), ...cards().map(part => part())], summary: () => summary };
  }
  const parts = createMemo(mapArray(blocks, ({ rows }) => {
    const listed = visibleBlock(rows, input.visible);
    const section = listSection(() => {
      const out: Row[] = [];
      appendFlatCards(out, listed(), input, !!header?.collapsed);
      return out;
    });
    return { listed, section };
  }));
  const heading = createMemo(() => {
    if (!header) return [];
    const total = parts().reduce((n, part) => n + part.listed().length, 0);
    return total ? [projectHeader(header, total, counts)] : [];
  });
  const summary = createMemo(() => {
    const total = { shown: 0, working: 0, attention: 0 };
    for (const part of parts()) {
      const c = part.section.summary()();
      total.shown += c.shown;
      total.working += c.working;
      total.attention += c.attention;
    }
    return total;
  });
  return { parts: () => [heading(), ...parts().flatMap(part => part.section.parts())], summary: () => summary };
}

// Only separate a trailing run of ordinary cards when we can prove that
// every edge lies in the preceding rows. Missing or external parents,
// collapsed teams and deeper trees retain the full placement algorithm
// (including its depth limit, cycle ordering and synthetic containers).
function treePrefix(rows: Session[], targets: Map<string, string>, children: number, previous?: Session[]) {
  if (!children || children !== targets.size) return;
  const pending = new Set(targets.keys());
  for (const key of targets.values()) {
    if (targets.has(key) || teamCollapsed(key)) return;
    pending.add(key);
  }
  // A single page can fill a whole project block. Stop at the last
  // endpoint, even inside that block. Keys are immutable for membership.
  return untrack(() => {
    for (let i = 0; i < rows.length; i++) {
      pending.delete(rows[i].key);
      if (pending.size) continue;
      const end = i + 1;
      if (previous?.length === end && previous.every((row, j) => row === rows[j])) return previous;
      return end === rows.length ? rows : rows.slice(0, end);
    }
  });
}

// Keep the existing flat blocks beyond the cut. Only the block containing
// the last endpoint can have a partial tail. Reuse that slice while the
// enclosing block stays intact, even when later blocks change.
function afterTree(inputs: () => ProjectBlock[], length: number) {
  const boundary = createMemo(() => {
    const blocks = inputs();
    let remaining = length;
    for (let i = 0; i < blocks.length; i++) {
      const block = blocks[i];
      if (remaining <= block.rows.length) return { block, skip: remaining, next: i + 1 };
      remaining -= block.rows.length;
    }
  }, undefined, { equals: (a, b) => a?.block === b?.block && a?.skip === b?.skip && a?.next === b?.next });
  const remainder = createMemo(() => {
    const cut = boundary();
    if (cut && cut.skip < cut.block.rows.length) return { id: cut.block.id, rows: cut.block.rows.slice(cut.skip) };
  });
  return () => {
    const blocks = inputs().slice(boundary()?.next);
    const part = remainder();
    if (part) blocks.unshift(part);
    return blocks;
  };
}

function linkedSection(view: ReturnType<typeof projectView>, project: ProjectInput) {
  const { id, inputs } = view;
  const members = createMemo(() => listedMembers().get(id));
  // A new page anywhere can change a parent's identity. Only look up
  // linked children and keep the tree if their targets still agree.
  const linkBlocks = createMemo(mapArray(inputs, block => createMemo(() => block.rows.filter(row => row.parent))));
  const linked = createMemo(() => linkBlocks().flatMap(links => links()));
  const targets = createMemo(() => {
    const keys = new Map<string, string>();
    for (const row of linked()) {
      const key = parentKeyOf()(row);
      if (key) keys.set(row.key, key);
    }
    return keys;
  }, undefined, { equals: sameEntries });
  const visible = (project.filter === "active" || project.filter === "background") ? blockVisibility(() => inputs().map(block => block.rows), project.visible) : project.visible;
  const build = (rows: Session[], forceHeader: boolean) => groupRows({ ...project, forceHeader, visible,
    members: new Map([[id, rows]]), parentKey: row => targets().get(row.key) });
  const eligible = createMemo(() => !project.selected && showAll(project) && !view.totals().rosters);
  const prefix = createMemo<Session[] | undefined>(previous => {
    if (project.sessionGroups.size || !eligible()) return;
    const rows = members();
    return rows && treePrefix(rows, targets(), linked().length, previous);
  });
  const layout = createMemo(() => {
    const head = prefix();
    if (!head) return listSection(() => {
      const rows = members();
      return rows ? build(rows, true) : [];
    });
    const tree = listSection(() => build(head, false));
    return flatSection(view, project, { tail: afterTree(inputs, head.length), parts: tree.parts });
  });
  return { parts: () => layout().parts(), summary: () => layout().summary() };
}

// Own one computation per project so changing selection can reuse the
// ordered cards, including their parent chains and child rows.
const sections = createMemo(() => {
  if (stateFilter() === "archived") return undefined;
  const scope = listScope(true);
  const input = { ...scope, headerCounts: countBlocks, compact: () => false };
  const plain = !scope.selected && !scope.sessionGroups.size;
  if (!scope.independent) return { scope, single: listSection(() => {
    const flat = plain && allFlat();
    return groupRows({ ...input, flat });
  }) };
  // Project-local groups need full placement only inside their own project.
  const projected = new Set(Array.from(scope.sessionGroups.keys(), key => listedProject(key) ?? defaultProject()));
  const groups = !scope.headings ? perProject().map(view => ({ id: view.id, ...flatSection(view, input) })) : scope.grouping.headers.map(header => {
    const current = createMemo(() => relations().get(header.id));
    const sessionGroups = projected.has(header.id) ? scope.sessionGroups : new Map();
    const project = { ...input, sessionGroups, grouping: { ...scope.grouping, headers: [header] }, forceHeader: true };
    const section = createMemo(() => {
      const view = current();
      if (!view) return listSection(() => []);
      return !scope.selected && !sessionGroups.size && view.flat() ? flatSection(view, project) : linkedSection(view, project);
    });
    return { id: header.id, parts: () => section().parts(), summary: () => section().summary() };
  });
  // A filter switch leaves the projects intact. Reuse one complete ordering
  // until a section changes, even if the change arrives while filtered.
  const all = createMemo(() => combinedRows(groups.flatMap(group => group.parts())));
  return { scope, groups, all };
});

function combinedRows(parts: Row[][]) {
  let joined: Row[] | undefined;
  return { parts, rows() {
    if (!joined) {
      joined = [];
      for (const part of parts) for (const row of part) joined.push(row);
    }
    return joined;
  } };
}

function exactRows(rows: Row[]) {
  return { rows: () => rows, parts: [rows], groups: undefined };
}

const rankedList = createMemo(() => {
  const model = sections();
  if (!model) return exactRows(archiveRows());
  if (model.single) {
    const combined = combinedRows(model.single.parts());
    if (needsCreationPlacement()) {
      const rows = withCreations(combined.rows(), model.scope);
      if (rows !== combined.rows()) return exactRows(rows);
    }
    return { ...combined, groups: [model.single] };
  }
  const projects = projectFilter();
  const wanted = new Set(projects);
  const groups = wanted.size ? model.groups.filter(group => wanted.has(group.id)) : model.groups;
  const combined = wanted.size ? combinedRows(groups.flatMap(group => group.parts())) : model.all();
  // An adopted creation can temporarily add a card outside the filters.
  if (needsCreationPlacement()) {
    const rows = withCreations(combined.rows(), { ...model.scope, projects, members: model.scope.headings ? model.scope.members : listedMembers() });
    if (rows !== combined.rows()) return exactRows(rows);
  }
  return { ...combined, groups };
});
// All consumers of the displayed order, including Shift ranges, keyboard
// navigation and the strip, must see the same rows. Never write these
// temporary positions to organization ranks.
type Held = RevealTail & { project: string; ranks: number[]; status: string };
const [tail, setTail] = createSignal<Held>();
const rankOf = (id: string) => groups[id]?.rank ?? Number.MAX_SAFE_INTEGER;
export function holdRevealTail(value?: RevealTail) {
  const project = value && groups[value.ids[0]]?.group;
  const status = value && catalog.computers[value.computer]?.status;
  setTail(value && project && status ? { ...value, project, status, ranks: value.ids.map(rankOf) } : undefined);
}

const tailView = createMemo(() => {
  const request = tail();
  if (!request) return;
  const { project, ids, ranks } = request;
  let count = 0;
  // A cancelled request stays cancelled if the user returns to the same
  // selection or a later page happens to restore the previous geometry.
  return createMemo(() => {
    if (count < 0) return;
    const view = rankedList(), scope = sections()?.scope;
    if (selectedKey() === request.key && catalogFilling(request.computer) &&
        catalog.computers[request.computer]?.status === request.status &&
        view.groups && scope?.headings && !scope.selected && !scope.sessionGroups.size &&
        !projectFilter().length && showAll(scope) && relations().get(project)?.flat() &&
        "h:" + (listedProject(request.key) ?? defaultProject()) === request.header &&
        ids.every((id, i) => groups[id]?.group === project && rankOf(id) === ranks[i])) {
      const result = untrack(() => keepTail(view.parts, request, project, ranks[0], rankOf));
      if (result && result.count >= count) {
        count = result.count;
        return { ...combinedRows(result.parts), groups: view.groups };
      }
    }
    count = -1;
  });
});
export const heldNeighbours = createMemo(() => tailView()?.() ? tail()?.ids : undefined);
const visibleList = createMemo(() => tailView()?.() ?? rankedList());

// Only commands that need the complete order pay for a flat array. Keep
// its identity for the same projection, including a return from a filter.
export const listRows = () => visibleList().rows();

/** Preserve project boundaries for layout. Archives, team placement and
 * temporary creation rows can have their own order, so use their exact list. */
export function listParts(rows?: Row[]): Row[][] {
  const view = visibleList();
  return !rows || view.rows() === rows ? view.parts : [rows];
}

/**
 * The live list's rows with every project and parent team open: the logical
 * order that attention navigation searches, including the sessions a
 * collapsed project or team hides, each child still under its parent
 * (window-commands.ts). Computed on demand, never kept.
 */
export function rowsAllOpen(): Row[] {
  if (stateFilter() === "archived") return [];
  const scope = listScope();
  const grouping = { ...scope.grouping, headers: scope.grouping.headers.map((header) => ({ ...header, collapsed: false })) };
  return groupRows({ ...scope, grouping, teamCollapsed: () => false });
}

/** The list footer's counts of the cards shown (SessionsWindowRows.cpp:468-474). */
export function summarize(rows: readonly Row[], up: (s: Session) => boolean) {
  let shown = 0, working = 0, attention = 0;
  for (const r of rows) {
    if (r.type !== "card") continue;
    shown++;
    const s = countRow(r.session);
    if (isWorking(s, up(s))) working++;
    if (countedAttention(s, up(s))) attention++;
  }
  return { shown, working, attention };
}

// A single status change should not revisit every project's counters.
// The same group array can also outlive many pages of newly loaded rows.
const summaryGroups = createMemo(() => visibleList().groups);
const summaryParts = createMemo(() => {
  const groups = summaryGroups();
  if (!groups) return countBlocks(listRows(), part => summarize(part, online));
  return countBlocks(groups, page => {
    const total = { shown: 0, working: 0, attention: 0 };
    for (const group of page) {
      const part = group.summary()();
      total.shown += part.shown;
      total.working += part.working;
      total.attention += part.attention;
    }
    return total;
  });
});
export const shownSummary = createMemo(() => summaryParts()());

// A project filter selects existing totals. Its own picker still counts every
// project, while the two other pickers follow the project selection.
function sameEntries<T>(a: Map<string, T>, b: Map<string, T>) {
  if (a.size !== b.size) return false;
  for (const [key, count] of a) if (b.get(key) !== count) return false;
  return true;
}

// Reuse the row subscriptions held by the other counts instead of
// observing each account field of every session. Bound recomputation in
// a single large project as well as many small ones.
function choiceBlocks(id: string, rows: readonly Session[]) {
  const parts = [];
  for (let start = 0; start < rows.length; start += 64) {
    const part = rows.slice(start, start + 64);
    // On All with no other scopes, only the computer and account binding
    // can affect these three maps. Membership and project are fixed for the
    // lifetime of this block. Copy scalars because Solid reconciles in place.
    let inputs: (string | undefined)[] | undefined;
    parts.push(createMemo((previous: ReturnType<typeof scopeCounts> | undefined) => {
      const filter = stateFilter(), scope = otherScopes();
      const counted = part.map(countRow);
      if (filter === "all" && !scope.machines.length && !scope.accounts.length && !scope.speed && !scope.folder) {
        let same = !!inputs;
        inputs ??= new Array(counted.length * 5);
        let i = 0;
        for (const row of counted) {
          if (inputs[i] !== row.computer || inputs[i + 1] !== row.cmd || inputs[i + 2] !== row.accountProvider ||
              inputs[i + 3] !== row.accountId || inputs[i + 4] !== row.accountHome) {
            inputs[i] = row.computer;
            inputs[i + 1] = row.cmd;
            inputs[i + 2] = row.accountProvider;
            inputs[i + 3] = row.accountId;
            inputs[i + 4] = row.accountHome;
            same = false;
          }
          i += 5;
        }
        if (same && previous) return previous;
      } else inputs = undefined;
      return scopeCounts(counted, () => id, scope, s => listedByFilter(s, filter));
    }, undefined, {
      // A heartbeat rarely changes a choice. Leave the other blocks and
      // the chooser totals alone when this block still counts the same.
      equals: (a, b) => a === b || (sameEntries(a.machine, b.machine) && sameEntries(a.project, b.project) && sameEntries(a.account, b.account)),
    }));
  }
  return parts;
}

const selectedProjects = createMemo(() => new Set(projectFilter()));

function sumTabs(groups: readonly ReturnType<typeof projectView>[], wanted?: Set<string>) {
  const total = { all: 0, active: 0, attention: 0, working: 0, paused: 0, background: 0 };
  for (const group of groups) {
    if (wanted && !wanted.has(group.id)) continue;
    const part = group.totals();
    total.all += part.all;
    total.active += part.active;
    total.attention += part.attention;
    total.working += part.working;
    total.paused += part.paused;
    total.background += part.background;
  }
  return total;
}

const allTabs = createMemo(() => countBlocks(perProject(), sumTabs));
export const filterCounts = createMemo(() => selectedProjects().size ? sumTabs(perProject(), selectedProjects()) : allTabs()());

function emptyChoices(): ReturnType<typeof scopeCounts> {
  return { machine: new Map(), project: new Map(), account: new Map() };
}

function addChoices(total: ReturnType<typeof scopeCounts>, id: string, part: ReturnType<typeof scopeCounts>) {
  const count = part.project.get(id);
  if (count) total.project.set(id, (total.project.get(id) ?? 0) + count);
  for (const [key, value] of part.machine) total.machine.set(key, (total.machine.get(key) ?? 0) + value);
  for (const [key, value] of part.account) total.account.set(key, (total.account.get(key) ?? 0) + value);
}

// Keep the all-project totals across filter toggles. Visit selected
// projects in list order to preserve first-seen machine order.
function sumChoices(wanted?: Set<string>) {
  const total = emptyChoices();
  for (const group of perProject()) {
    if (wanted && !wanted.has(group.id)) continue;
    addChoices(total, group.id, group.choices());
  }
  return total;
}
const allChoices = createMemo(() => sumChoices());
export const pickerCounts = createMemo(() => {
  if (stateFilter() === "archived") {
    return scopeCounts(archive.rows(), projectOf, scopes(), s => archive.includes((s as { archivedAt?: number }).archivedAt ?? 0));
  }
  const wanted = selectedProjects();
  if (!wanted.size) return allChoices();
  const { machine, account } = sumChoices(wanted);
  return { machine, account, project: allChoices().project };
});

/** Machines with their session counts, in first-seen order (the machine filter's choices). */
export const machineChoices = createMemo(() => archiveMachineChoices(fleet(), pickerCounts().machine));

/** Projects with members and their member counts, in the organization's order (the project filter's choices, by id). */
export const projectChoices = createMemo(() => {
  const g = grouping();
  return archiveProjectChoices(g, pickerCounts().project, projectFilter());
});
