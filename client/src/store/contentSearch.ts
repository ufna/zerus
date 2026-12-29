import { searchFilter, searchMetadata, searchPin } from "./searchScope";
import { monitorIndex, searchMachines } from "./searchIndex";
import { batch, createEffect, createMemo, createRoot, createSignal, on } from "solid-js";
import { Channel, invoke } from "@tauri-apps/api/core";
import { inTauri } from "../bridge";
import { catalog, computerFresh, orderedRows } from "./catalog";
import { archive, archivedSession, fleet } from "./archive";
import { defaultProject, groups } from "./organization";
import { bindSearchRow, machineFilter, matchesFilter, page, projectFilter, accountFilter, speedFilter, folderFilter, search, selectedKey, setDetailTab, setSelectedKey, setSubagentOpen, stateFilter } from "./ui";
import { compileScopes } from "../ui/sessions/scope-filters";
import { pageHidden } from "./visibility";
import { notify, bindSearchActionRow } from "./actions";
import { SEARCH_ROWS, SEARCH_HOSTS, createContentSearch, identityMatches, matchedIdentity, metadataMatches, searchCount, searchRows, type FoundHit, type SearchReply } from "./content-search-model";
import { clearSearchPreview, searchPreview, setSearchPreview } from "./searchSelection";
import { searchCards } from "./creations";
import type { Session } from "../ui/sessions/types";
import { trNoop, tr } from "../i18n";

// Group only complete calls. A clipped excerpt is not a call identity.
export function groupCalls(items: SearchItem[], expanded: Set<string>) {
  const calls = new Map<string, SearchItem>();
  const visible: SearchItem[] = [];
  for (const item of items) {
    const hit = item.found?.hit;
    if (hit?.category !== "tool" || hit.content_truncated || !hit.event.detail) { visible.push(item); continue; }
    const key = JSON.stringify([item.session.key, hit.event.detail]);
    const first = calls.get(key);
    if (!first) {
      const row = { ...item };
      calls.set(key, row); visible.push(row);
    } else if (expanded.has(first.id)) visible.push(item);
    else first.repeats = (first.repeats ?? 1) + 1;
  }
  return visible;
}

export interface SearchItem { groupSize?: number; collapsed?: boolean; repeats?: number; id: string; session: Session; found?: FoundHit; run: string; conversation: string; matched?: string }
export const STALE_SEARCH = trNoop("This session changed. Search again to see its current history.");
export { identityMatches, metadataMatches } from "./content-search-model";

export const { contentSearch, searchItems, searchStatus, searchSummary, expandCalls, toggleGroup, activateSearchItem, searchCursor, setSearchCursor } = createRoot(() => {
  const contentSearch = createContentSearch({
    async read(computer, query, generation, scope, publish) {
      if (!inTauri()) throw new Error(tr("Contents search needs the desktop app."));
      const preview = new Channel<SearchReply>();
      preview.onmessage = publish;
      try {
        return await invoke<SearchReply>("content_search", { computer, query, generation, scope, preview });
      } finally {
        const name = hosts().find((host) => host.computer === computer)?.machine;
        if (name !== undefined) monitorIndex(computer, name);
      }
    },
    cancel: (through) => { if (inTauri()) void invoke("cancel_content_search", { through }).catch(() => {}); },
  });
  const [held, setHeld] = createSignal<Session>();
  // The result row the keyboard or a click chose (Qt's current row), shared by
  // the results list and the window's next and previous commands; a new query
  // starts without one.
  const [searchCursor, setSearchCursor] = createSignal("");
  createEffect(on([search, searchFilter, searchPin], () => {
    setSearchCursor(""); clearSearchPreview(); setExpanded(new Set<string>()); setFolded(new Set<string>());
  }, { defer: true }));
  const heldRow = (key: string) => held()?.key === key ? held() : undefined;
  bindSearchRow(heldRow); bindSearchActionRow(heldRow);
  const liveRow = (computer: string, hit: FoundHit["hit"]) =>
    (hit.run_id ? catalog.rows[`${computer}\nrun:${hit.run_id}`] : undefined) ?? catalog.rows[`${computer}\nname:${hit.name}`];
  const hosts = createMemo(() => {
    const pin = searchPin();
    if (pin) return [{ computer: pin.computer, machine: pin.machine, online: computerFresh(pin.computer) }];
    return fleet()
      .filter((host) => !machineFilter().length || machineFilter().includes(host.machine))
      .filter((host) => !folderFilter() || folderFilter()!.computer === host.computer)
      .map((host) => ({ ...host, online: computerFresh(host.computer) }));
  });
  createEffect(() => {
    const active = page() === "sessions" && !pageHidden();
    searchMachines(active && search().trim() ? hosts().slice(0, SEARCH_HOSTS) : []);
    contentSearch.configure(search(), hosts(), active, false, { filter: searchFilter(), target: searchPin()?.target });
  });
  createEffect(() => { if (!search().trim()) clearSearchPreview(); if (held()?.key !== selectedKey()) setHeld(undefined); });
  const scoped = createMemo(() => compileScopes({ machines: machineFilter(), projects: projectFilter(), accounts: accountFilter(), speed: speedFilter(), folder: folderFilter() }));
  const accepts = (row: Session, group: string) => matchesFilter(row, stateFilter()) && scoped()(row, group)
    && (stateFilter() !== "archived" || archive.includes((row as { archivedAt?: number }).archivedAt ?? 0));
  const item = (row: Session, id: string, found?: FoundHit, matched?: string): SearchItem => ({
    id, session: row, run: row.runId ?? "", conversation: row.conversationId ?? "", found, matched,
  });
  // A reply from another computer should only regroup the bounded matches,
  // without scanning the entire session catalog again.
  const metadataPage = createMemo(() => {
    const items: SearchItem[] = [];
    const query = search().trim(); if (!query || !searchMetadata()) return { items, limited: false };
    const metadata = stateFilter() === "archived" ? archive.rows() : orderedRows();
    for (const row of metadata) {
      const group = (row as { group?: string }).group ?? groups[row.key]?.group ?? defaultProject();
      if (!accepts(row, group) || !metadataMatches(row, query)) continue;
      if (items.length >= 300) return { items, limited: true };
      items.push(item(row, `metadata:${row.key}`, undefined, matchedIdentity(row, query)));
    }
    return { items, limited: false };
  });
  const built = createMemo(() => {
    const page = metadataPage();
    if (!search().trim()) return page;
    const entries = [...page.items];
    for (const found of contentSearch.hits()) {
      const hit = found.hit;
      const row = hit.archive_id && hit.session ? archivedSession(found.computer, found.machine, { ...hit.session, group: hit.group }) : liveRow(found.computer, hit);
      const group = hit.archive_id ? hit.group : row ? groups[row.key]?.group ?? defaultProject() : "";
      const pin = searchPin();
      const target = pin?.target;
      const matches = !pin || (found.computer === pin.computer && hit.name === target?.name &&
        hit.run_id === target.run_id && hit.conversation_id === target.conversation_id && hit.archive_id === target.archive_id);
      if (matches && identityMatches(row, hit) && (pin || accepts(row, group))) entries.push(item(row, `${row.key}\n${hit.message_id}`, found));
    }
    const grouped = searchRows(entries, searchPin() ? { rows: 100, perSession: 100 } : undefined);
    return { items: grouped.rows, limited: page.limited || grouped.limited };
  });
  // Someone can open an index hit before the fresh page supplies its
  // neighbours. Keep that saved message pinned while filling in its context.
  createEffect(on(built, ({ items }) => {
    const p = searchPreview();
    if (!p || p.hit.context || p.query !== search().trim()) return;
    const fresh = items.find(item => item.session.key === p.key && item.run === p.run
      && item.conversation === p.conversation && item.found?.hit.message_id === p.hit.message_id)?.found?.hit;
    if (fresh?.context && fresh.archive_id === p.hit.archive_id && fresh.role === p.hit.role
      && fresh.at === p.hit.at && fresh.event.detail === p.hit.event.detail) {
      setSearchPreview({ ...p, hit: { ...p.hit, context: fresh.context } });
    }
  }));
  const [expanded, setExpanded] = createSignal(new Set<string>());
  function expandCalls(id: string) { setExpanded((old) => new Set([...old, id])); }
  const [folded, setFolded] = createSignal(new Set<string>());
  function toggleGroup(key: string) {
    setFolded((old) => {
      const next = new Set(old);
      if (next.has(key)) next.delete(key); else next.add(key);
      return next;
    });
  }
  const searchItems = createMemo(() => {
    const rows = groupCalls(built().items, expanded());
    if (searchPin()) return rows;
    const visible: SearchItem[] = [];
    let headingBudget = SEARCH_ROWS - rows.length;
    for (let start = 0; start < rows.length;) {
      const first = rows[start];
      const key = first.session.key;
      let end = start + 1;
      while (end < rows.length && rows[end].session.key === key) end++;
      const count = end - start - (first.found ? 0 : 1);
      if (count > 1 && (!first.found || headingBudget > 0)) {
        if (first.found) headingBudget--;
        const collapsed = folded().has(key);
        visible.push({ ...first, found: undefined, repeats: undefined, id: first.found ? `group:${key}` : first.id, groupSize: count, collapsed });
        if (!collapsed) visible.push(...rows.slice(first.found ? start : start + 1, end));
      } else visible.push(...rows.slice(start, end));
      start = end;
    }
    return visible;
  });
  const searchSummary = createMemo(() => {
    const items = built().items;
    const count = items.filter((item) => item.found).length;
    const label = [...search().trim()].length < 2 ? tr("Type 2+ characters to search message contents")
      : searchPin() ? tr("Matches %1", count)
      : searchCount(count, new Set(items.map((item) => item.session.key)).size, searchMetadata() ? searchCards().length : 0);
    const limited = contentSearch.limited() || built().limited;
    const issues = new Set(contentSearch.errors());
    if (!searchPin() && accountFilter().length) for (const found of contentSearch.hits()) {
      if (found.hit.archive_id && found.hit.session?.account_binding_reported === false) issues.add(`${found.machine}: contents unavailable`);
    }
    return { label, limited, issues: [...issues] };
  });
  const searchStatus = createMemo(() => {
    const { label, limited, issues } = searchSummary();
    return [label, contentSearch.busy() ? tr("Searching…") : "", limited ? tr("Limited history searched") : "",
      ...issues].filter(Boolean).join(" — ");
  });
  function activateSearchItem(item: SearchItem) {
    const current = searchItems().find((candidate) => candidate.id === item.id);
    const row = item.session.archiveId ? current?.session : catalog.rows[item.session.key];
    if (!current || !row || row.name !== item.session.name || (row.runId ?? "") !== item.run || (row.conversationId ?? "") !== item.conversation) { notify("error", tr(STALE_SEARCH), true); return; }
    batch(() => {
      if (row.archiveId) setHeld(row);
      setSelectedKey(row.key); setSubagentOpen(undefined); setDetailTab("activity");
      if (item.found) setSearchPreview({ key: row.key, run: row.runId ?? "", conversation: row.conversationId ?? "", query: search().trim(), hit: item.found.hit });
      else clearSearchPreview();
    });
  }
  return { contentSearch, searchItems, searchStatus, searchSummary, expandCalls, toggleGroup, activateSearchItem, searchCursor, setSearchCursor };
});
