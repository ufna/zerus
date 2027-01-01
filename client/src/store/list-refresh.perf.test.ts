import { batch, createMemo, createRoot, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { emptyBatch, type Batch } from "../types";
import { filterCounts, groupMembers, membersByGroup, mergeRankedPage, rerankOne, hasParents, listParts, listRows, pickerCounts, projectChoices, rowsAllOpen, shownSummary, summarize, type Row } from "../ui/sessions/model";
import { applyBatch, catalog, computerFresh, orderedRows } from "./catalog";
import * as blocks from "./countBlocks";
import { desktopService } from "./desktopService";
import { applyGrouping, bindArchivedGroups, createMembershipReader, defaultProject, grouping, groups } from "./organization";
import { archive } from "./archive";
import { projectListFixture } from "./projectListFixture";
import { counts, setAccountFilter, setCompactRows, setMachineFilter, setProjectFilter, setSelectedKey, setStateFilter } from "./ui";
import { accountBinding } from "../ui/sessions/scope-filters";
import * as scopeFilters from "../ui/sessions/scope-filters";
import { machineMeta } from "./testing";
import { setTeamCollapsed } from "./teamCollapse";
import { findTaskSession, projectSessions } from "./taskContext";

vi.hoisted(() => { vi.stubGlobal("location", new URL("http://localhost/")); });

// Opt in with ZERUS_LIST_ROWS=20000. Exercise the app's reactive model,
// including its subscribers, without DOM layout or transport.
const node = globalThis as unknown as {
  process: { env: Record<string, string | undefined>; stdout: { write(text: string): void } };
};
const size = Number(node.process.env.ZERUS_LIST_ROWS);
const projects = Number(node.process.env.ZERUS_LIST_PROJECTS ?? 100);
const updates = Number(node.process.env.ZERUS_LIST_UPDATES ?? 10);
const header = (id: string) => ({
  id, name: id, color: null, accessible: true, collapsed: false, is_default: id === "ungrouped", palette: 0,
});
function apply(part: Partial<Batch>) {
  const update = { ...emptyBatch(), ...part };
  batch(() => { applyBatch(update); applyGrouping(update); });
}

it.skipIf(!size)("measures one status change and one project filter in the session list", () => {
  expect(Number.isInteger(size) && size >= projects && size <= 100_000).toBe(true);
  const samples: Record<string, number[]> = {};
  function measure(label: string, change: () => void) {
    const start = performance.now();
    change();
    listRows();
    filterCounts();
    projectChoices();
    shownSummary();
    (samples[label] ??= []).push(performance.now() - start);
  }
  const { row, rows, initial: snapshot } = projectListFixture(size, projects);
  measure("initial", () => apply(snapshot));
  expect(shownSummary().shown).toBe(size);
  const initial = listRows();
  expect(updates).toBeLessThanOrEqual(size);
  for (let i = 0; i < updates; i++) {
    measure("unchanged", () => apply({ upserts: [row(i)] }));
    measure("working", () => apply({ upserts: [row(i, true)] }));
    expect(shownSummary().working).toBe(i + 1);
    expect(filterCounts().working).toBe(i + 1);
    expect(listRows() === initial).toBe(true);
    const first = listRows()[0];
    expect(first.type === "header" && first.working).toBe(Math.floor(i / projects) + 1);
  }
  for (let i = 0; i < Math.min(5, projects); i++) {
    measure("select", () => setSelectedKey(rows[i].computer + "\n" + rows[i].key));
    measure("taskLookup", () => {
      const target = findTaskSession()({ host: "", id: "run_id:run-" + i, name: "", known: true });
      expect(target?.key).toBe("\nrun:" + i);
    });
    measure("filter", () => setProjectFilter([`p${i}`]));
    expect(shownSummary().shown).toBe(Math.ceil((size - i) / projects));
    measure("clear", () => setProjectFilter([]));
    expect(shownSummary().shown).toBe(size);
  }
  for (let i = 0; i < 6; i++) {
    measure("compact", () => setCompactRows("\nrun:0", i % 2 === 0));
    const first = listRows().find(r => r.id === "\nrun:0");
    expect(first?.type === "card" && first.compactRow).toBe(i % 2 === 0);
    expect(shownSummary().shown).toBe(size);
  }
  node.process.stdout.write(JSON.stringify({ size, projects, updates, milliseconds: samples }) + "\n");
}, 180_000);

it("keeps a page incremental when a project revision sends assignments ahead of rows", () => {
  const { initial, row } = projectListFixture(6, 2);
  apply({ ...initial, replaces: [{ computer: "", rows: [row(0), row(1)] }], groups: initial.groups.slice(0, 2) });
  setSelectedKey("\nrun:0");
  const read = createMembershipReader();
  read();
  const future = Array.from({ length: 4200 }, (_, i) =>
    ({ computer: "", key: "run:" + (i + 2), group: "p0", rank: i + 1025 }));
  apply({ upserts: [row(2)], groups: future });
  expect(read().from).toBe(2);
  const before = membersByGroup();
  apply({ groups: [{ ...future[1], rank: 1 }] });
  apply({ removes: [{ computer: "", key: future.at(-1)!.key }] });
  expect(groups["\n" + future.at(-1)!.key]).toBeUndefined();
  expect(membersByGroup() === before).toBe(true);
  apply({ upserts: [row(3)] });
  expect(read().from).toBe(3);
  const keys = () => membersByGroup().get("p0")!.map(s => s.key);
  expect(keys()).toEqual(["\nrun:3", "\nrun:0", "\nrun:2"]);
  expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0", "\nrun:2", "\nrun:3"]);
  // Even the last assignment can move an existing row. Its old project
  // and the new one must both agree with a full pass.
  apply({ upserts: [row(4)], groups: [...future.slice(3).map(g => ({ ...g, rank: 10 })),
    { ...future[0], group: "p1", rank: 1 }] });
  expect(read().from).toBe(0);
  expect(keys()).toEqual(["\nrun:3", "\nrun:0", "\nrun:4"]);
  expect(membersByGroup().get("p1")!.map(s => s.key)).toEqual(["\nrun:2", "\nrun:1"]);
  expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0", "\nrun:3", "\nrun:4"]);
  setSelectedKey(undefined);
  apply({ replaces: [{ computer: "", rows: [] }] });
  expect(groups["\nrun:5"]).toBeUndefined();
});

it("repositions one existing member without scanning ranks or mutating the old page", () => {
  const rows = Array.from({ length: 10_000 }, (_, i) => ({ rank: i * 2 }));
  const before = rows.slice();
  for (const at of [0, 5000, 9999]) for (const value of [-1, 21, 10001, 19999]) {
    let reads = 0;
    rows[at].rank = value;
    const sorted = rerankOne(rows, rows[at], row => { reads++; return row.rank; });
    expect(reads).toBeLessThan(17);
    const expected = before.slice().sort((x, y) => x.rank - y.rank);
    expect(sorted?.length).toBe(expected.length);
    expect(sorted?.every((row, i) => row === expected[i])).toBe(true);
    expect(rows.every((row, i) => row === before[i])).toBe(true);
    rows[at].rank = at * 2;
  }
  rows[200].rank = 2;
  expect(rerankOne(rows, rows[200], row => row.rank)).toBeUndefined();
  expect(rerankOne(rows, { rank: 1 }, row => row.rank)).toBeUndefined();
});

it("keeps late assignments, ties and mixed moves equal to the full stable sort", () => {
  const { initial, row } = projectListFixture(12, 2);
  const grouping = { ...initial.grouping, default_project: "p0" };
  apply({ ...initial, grouping, replaces: [{ computer: "", rows: [row(0), row(2)] }], groups: [initial.groups[2]] });
  setSelectedKey("\nrun:2");
  const original = projectSessions();
  expect(original.map(s => s.key)).toEqual(["\nrun:0", "\nrun:2"]);
  const check = () => {
    const full = groupMembers(catalog.order, catalog.rows, groups, defaultProject());
    const keys = (m: typeof full) => Array.from(m, ([id, rows]) => [id, rows.map(s => s.key)]);
    expect(keys(membersByGroup())).toEqual(keys(full));
  };
  apply({ upserts: [row(0, true), row(1)], groups: [initial.groups[0], initial.groups[1]] });
  check();
  expect(projectSessions()).toBe(original);
  apply({ upserts: [row(3)], groups: [{ ...initial.groups[0], rank: initial.groups[2].rank }, initial.groups[3]] });
  check();
  expect(projectSessions()).toBe(original);
  apply({ upserts: [row(4)], groups: [{ ...initial.groups[0], group: "p1" }, initial.groups[4]] });
  check();
  expect(projectSessions().map(s => s.key)).toEqual(["\nrun:2", "\nrun:4"]);
  apply({ upserts: [row(5)], groups: [{ ...initial.groups[1], rank: 6000 },
    { ...initial.groups[2], rank: 7000 }, initial.groups[5]] });
  check();
  setSelectedKey(undefined);
});

it("keeps completed card blocks through sync notices and applies real layout and placement changes", () => {
  const { initial, rows } = projectListFixture(514, 2);
  const notice = () => ({ ...initial.grouping, headers: initial.grouping.headers.map(h => ({ ...h })),
    busy: true, ready: false, status: "Syncing" });
  apply({ ...initial, replaces: [{ computer: "", rows: rows.slice(0, 512) }], groups: initial.groups.slice(0, 512) });
  const before = listRows();
  const blocks = listParts().filter(part => part.length === 256);
  expect(blocks).toHaveLength(2);
  apply({ grouping: notice() });
  expect(grouping()).toMatchObject({ busy: true, ready: false, status: "Syncing" });
  expect(listRows()).toBe(before);
  apply({ grouping: initial.grouping, groups: initial.groups.slice(512), upserts: rows.slice(512) });
  expect(grouping().busy).toBe(false);
  for (const block of blocks) expect(listParts().includes(block)).toBe(true);
  expect(shownSummary().shown).toBe(514);

  apply({ grouping: notice(), groups: [{ ...initial.groups[0], group: "p1" }] });
  expect(listRows()[0]).toMatchObject({ type: "header", project: "p0", total: 256 });
  const next = notice();
  Object.assign(next.headers[0], { name: "Renamed", color: "#123456", palette: 3, collapsed: true });
  next.headers.reverse();
  apply({ grouping: next });
  expect(listRows()[0]).toMatchObject({ type: "header", project: "p1", total: 258 });
  expect(listRows().at(-1)).toMatchObject({ type: "header", project: "p0", name: "Renamed",
    color: "#123456", palette: 3, collapsed: true });
  expect(listRows().filter(r => r.type === "card")).toHaveLength(258);
  apply({ grouping: { ...next, loaded: false } });
  expect(listRows().every(r => r.type === "card")).toBe(true);
  expect(listRows()).toHaveLength(514);
  apply({ grouping: initial.grouping, replaces: [{ computer: "", rows: [] }] });
});

it("keeps the page order in parts until a command requests the whole list", () => {
  const { initial, rows } = projectListFixture(400, 2);
  apply({ ...initial, replaces: [{ computer: "", rows: rows.slice(0, 256) }] });
  const previous = listRows();
  const stable = listParts().find(part => part.length === 128)!;
  const read = vi.spyOn(stable, Symbol.iterator);
  try {
    apply({ upserts: rows.slice(256), groups: initial.groups.slice(256) });
    expect(shownSummary().shown).toBe(400);
    expect(listParts().includes(stable)).toBe(true);
    expect(read).not.toHaveBeenCalled();
  } finally { read.mockRestore(); }
  const current = listRows();
  expect(current).toBe(listRows());
  expect(current.map(r => r.id)).toEqual(listParts().flat().map(r => r.id));
  expect(previous).toHaveLength(258);
  expect(listParts(previous)).toEqual([previous]);
  setProjectFilter(["p1"]);
  expect(listParts().flat().map(r => r.id)).toEqual(current.slice(201).map(r => r.id));
  setProjectFilter([]);
  expect(listRows()).toBe(current);
});

it("keeps other layout blocks when one card changes height in a large project", () => {
  setProjectFilter([]);
  setSelectedKey(undefined);
  apply(projectListFixture(640, 1).initial);
  const before = listParts(listRows());
  expect(before.length).toBeGreaterThan(2);
  const target = "\nrun:350";
  setCompactRows(target, true);
  const after = listParts(listRows());
  const changed = after.filter((part, i) => part !== before[i]);
  expect(changed).toHaveLength(1);
  const card = changed[0].find(r => r.id === target);
  expect(card?.type === "card" && card.compactRow).toBe(true);
  expect(shownSummary().shown).toBe(640);
  setCompactRows(target, false);
  const expanded = listRows().find(r => r.id === target);
  expect(expanded?.type === "card" && expanded.compactRow).toBe(false);
});

it("keeps live header counts across block boundaries, project moves, disconnects and replacements", () => {
  setProjectFilter([]);
  setSelectedKey(undefined);
  const { row, rows } = projectListFixture(130, 2);
  const groups = rows.map(({ computer, key }, i) => ({
    computer, key, group: i < 129 ? "first" : "second", rank: (i + 1) * 1024,
  }));
  apply({
    replaces: [{ computer: "", rows }], computers: [{ computer: "", status: "live", attempt: 0 }], groups,
    grouping: {
      loaded: true, default_project: "first", ready: true, reason: null, busy: false,
      status: "", status_error: false, conflicts: 0, headers: [header("first"), header("second")],
    },
  });
  const original = listRows();
  const first = original[0];
  expect(first.type).toBe("header");
  apply({ upserts: [row(0, true), row(64, true), row(128, true)] });
  expect(listRows() === original).toBe(true);
  expect(first.type === "header" && first.working).toBe(3);
  expect(shownSummary()).toEqual({ shown: 130, attention: 0, working: 3 });
  setProjectFilter(["second"]);
  expect(filterCounts().working).toBe(0);
  setProjectFilter([]);
  expect(listRows() === original).toBe(true);
  setProjectFilter(["second"]);
  apply({ groups: [{ ...groups[64], group: "second" }] });
  expect(filterCounts().working).toBe(1);
  expect(shownSummary().shown).toBe(2);
  expect(projectChoices().map(p => p.count)).toEqual([128, 2]);
  setProjectFilter([]);
  expect(listRows() === original).toBe(false);
  expect(listRows().slice(-2).map(row => row.id)).toEqual(["\nrun:64", "\nrun:129"]);
  setProjectFilter(["second"]);
  apply({ computers: [{ computer: "", status: "reconnecting", attempt: 1 }] });
  expect(shownSummary().working).toBe(0);
  apply({ computers: [{ computer: "", status: "live", attempt: 0 }], replaces: [{ computer: "", rows: [row(129)] }] });
  expect(shownSummary()).toEqual({ shown: 1, attention: 0, working: 0 });
  expect(projectChoices().map(p => p.count)).toEqual([0, 1]);
  setProjectFilter([]);
});

it("updates project freshness without revisiting settled rows or dropping remote counts", () => {
  const { initial, row } = projectListFixture(256, 1);
  const remote = { ...row(350, true), computer: "remote" };
  remote.row.child_attention = true;
  const delay = (local_catalog_delayed: boolean) => desktopService.apply({
    connected: true, local_catalog_delayed, epoch: "fixture", generation: 1, background: {},
    attention_counts: null, automatic_approvals: false, details_available: true, code: "",
  });
  apply({ ...initial,
    computers: [...initial.computers, { computer: "remote", status: "live", attempt: 0 }],
    replaces: [...initial.replaces, { computer: "remote", rows: [remote] }],
    groups: [...initial.groups, { computer: "remote", key: remote.key, group: "p0", rank: 300000 }],
  });
  const asking = row(24), background = row(90);
  asking.row.status = "attention";
  background.row.status = "background";
  apply({ upserts: [row(3, true), asking, background] });
  const capture = () => ({
    summary: shownSummary(), counts: filterCounts(),
    header: listRows().find(r => r.type === "header" && r.project === "p0"),
  });
  const read = vi.spyOn(blocks, "countRow");
  try {
    const current = capture();
    expect(current.summary).toMatchObject({ working: 3, attention: 2 });
    expect(current.counts.background).toBe(1);
    read.mockClear();
    delay(true);
    const delayed = capture();
    expect(delayed.summary).toMatchObject({ working: 1, attention: 1 });
    expect(delayed.header).toMatchObject({ working: 1, attention: 1 });
    expect(delayed.counts).toEqual({ ...current.counts, working: 1, background: 0 });
    delay(false);
    expect(capture().summary).toEqual(current.summary);
    expect(read).not.toHaveBeenCalled();

    delay(true);
    apply({ upserts: [row(3), row(24), row(90), row(115, true)] });
    expect(capture().summary).toMatchObject({ working: 1, attention: 1 });
    expect(filterCounts().background).toBe(0);
    read.mockClear();
    delay(false);
    expect(capture().summary).toMatchObject({ working: 2, attention: 1 });
    expect(filterCounts().working).toBe(2);
    expect(read).not.toHaveBeenCalled();
  } finally {
    read.mockRestore();
    delay(false);
    apply({ replaces: [{ computer: "remote", rows: [] }, { computer: "", rows: [] }] });
  }
});

it("keeps earlier task targets while a placement is pending and follows archive changes", () => {
  apply({ replaces: [{ computer: "", rows: [] }] });
  const { initial, row } = projectListFixture(10, 2);
  const key = "\nrun:2";
  const first = new Map([[key, { group: "p0" }]]);
  const lookup = vi.spyOn(first, "get");
  const [page, changePage] = createSignal(first);
  bindArchivedGroups(page);
  try {
    apply({ ...initial, replaces: [{ computer: "", rows: [row(0), row(1), row(2)] }], groups: initial.groups.slice(0, 2) });
    setSelectedKey("\nrun:0");
    const targets = projectSessions();
    expect(targets.map(s => s.key)).toEqual(["\nrun:0", key]);
    lookup.mockClear();
    for (const i of [3, 5, 7]) apply({ upserts: [row(i)], groups: [initial.groups[i]] });
    expect(lookup).not.toHaveBeenCalledWith(key);
    expect(projectSessions()).toBe(targets);

    // Neither a page on its own nor one arriving in the same batch as
    // another append may drop the archive subscription.
    changePage(new Map());
    expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0"]);
    batch(() => {
      changePage(new Map([[key, { group: "p0" }]]));
      apply({ upserts: [row(4)], groups: [initial.groups[4]] });
    });
    expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0", key, "\nrun:4"]);
    apply({ groups: [{ ...initial.groups[2], group: "p1" }] });
    expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0", "\nrun:4"]);
    setSelectedKey("\nrun:1");
    expect(projectSessions().map(s => s.key)).toEqual([1, 2, 3, 5, 7].map(i => "\nrun:" + i));
  } finally {
    bindArchivedGroups(archive.byKey);
    setSelectedKey(undefined);
    apply({ replaces: [{ computer: "", rows: [] }] });
  }
});

it("keeps task targets and reactive rows through same-project selection and assignment replays", () => {
  apply({ replaces: [{ computer: "", rows: [] }] });
  const { initial, row } = projectListFixture(130, 2);
  apply(initial);
  setSelectedKey("\nrun:0");
  const targets = projectSessions(), order = orderedRows(), list = listRows();
  expect(targets.length).toBe(65);
  setSelectedKey("\nrun:64");
  apply({ groups: initial.groups, upserts: [row(64, true)] });
  expect(projectSessions() === targets).toBe(true);
  expect(orderedRows() === order).toBe(true);
  expect(listRows() === list).toBe(true);
  expect(targets[32].status).toBe("working");
  expect(counts().working).toBe(1);
  const next = row(64);
  apply({ upserts: [{ ...next, row: { ...next.row, needs_attention: true, needs_action: true } }] });
  expect(counts().working).toBe(0);
  expect(shownSummary().attention).toBe(1);
  apply({ upserts: [next] });
  expect(shownSummary().attention).toBe(0);
  setSelectedKey("\nrun:1");
  expect(projectSessions()[0].key).toBe("\nrun:1");
  apply({ groups: [{ ...initial.groups[64], group: "p1" }] });
  expect(projectSessions().length).toBe(66);
  apply({ removes: [{ computer: "", key: "run:64" }] });
  expect(orderedRows().length).toBe(129);
  expect(projectSessions().length).toBe(65);
  setSelectedKey(undefined);
  expect(projectSessions()).toEqual([]);
});

it("keeps indexed task targets current through identity changes, archives and project switches", () => {
  apply({ replaces: [{ computer: "", rows: [] }] });
  const { initial, row } = projectListFixture(6, 2);
  apply(initial);
  setSelectedKey("\nrun:0");
  const target = { host: "", name: "", known: true, id: "run_id:run-2" };
  createRoot(dispose => {
    const lookup = vi.fn(() => findTaskSession()(target));
    const first = createMemo(lookup);
    expect(first()?.key).toBe("\nrun:2");
    apply({ upserts: [row(2, true)] });
    expect(first()?.status).toBe("working");
    expect(lookup).toHaveBeenCalledTimes(1);
    const renamed = row(2);
    renamed.row = { ...renamed.row, name: "claude/sample-project/new", launch_id: "new" };
    const byName = { ...target, name: renamed.row.name, id: "" };
    const byLaunch = { ...target, id: "launch_id:new" };
    const byId = createMemo(() => findTaskSession()(byLaunch));
    const named = createMemo(() => findTaskSession()(byName));
    apply({ upserts: [renamed] });
    expect(first()).toBeUndefined();
    expect(named()?.key).toBe("\nrun:2");
    expect(byId()?.key).toBe("\nrun:2");
    apply({ groups: [{ ...initial.groups[2], rank: 1 }] });
    expect(projectSessions().map(s => s.key)).toEqual(["\nrun:0", "\nrun:2", "\nrun:4"]);
    const duplicate = row(4);
    apply({ upserts: [{ ...duplicate, row: { ...duplicate.row, name: byName.name } }] });
    expect(named()).toBeUndefined();
    expect(byId()?.key).toBe("\nrun:2");
    apply({ upserts: [{ ...renamed, row: { ...renamed.row, state: "archived" } }] });
    expect(named()?.key).toBe("\nrun:4");
    expect(byId()).toBeUndefined();
    expect(projectSessions()).toHaveLength(2);
    apply({ upserts: [renamed] });
    expect(byId()?.key).toBe("\nrun:2");
    expect(projectSessions()).toHaveLength(3);
    setSelectedKey("\nrun:1");
    expect(byId()).toBeUndefined();
    apply({ groups: [{ ...initial.groups[2], group: "p1" }] });
    expect(byId()?.key).toBe("\nrun:2");
    apply({ removes: [{ computer: "", key: "run:2" }] });
    expect(byId()).toBeUndefined();
    setSelectedKey(undefined);
    dispose();
  });
});

it("resolves duplicates only within a computer and project and drops old replacement keys", () => {
  const { initial, row } = projectListFixture(4, 2);
  const local = row(0), remote = { ...local, computer: "peer" };
  const duplicate = { ...local, key: "run:1" };
  apply({ ...initial, upserts: [duplicate, remote],
    groups: [...initial.groups, { ...initial.groups[0], computer: "peer" }] });
  setSelectedKey("\nrun:0");
  const target = { host: "", id: "run_id:run-0", name: local.row.name, known: true };
  const find = () => findTaskSession()(target);
  expect(find()?.key).toBe("\nrun:0");
  expect(findTaskSession()({ ...target, host: "peer" })?.key).toBe("peer\nrun:0");
  expect(findTaskSession()({ ...target, host: null })).toBeUndefined();
  expect(findTaskSession()({ ...target, id: "", known: false })).toBeUndefined();
  expect(findTaskSession()({ ...target, id: "run_id:missing" })).toBeUndefined();
  apply({ groups: [{ ...initial.groups[1], group: "p0" }] });
  expect(find()).toBeUndefined();
  apply({ replaces: [{ computer: "", rows: [local] }, { computer: "peer", rows: [] }] });
  expect(find()?.key).toBe("\nrun:0");
  expect(findTaskSession()({ ...target, host: "peer" })).toBeUndefined();
  setSelectedKey(undefined);
  expect(find()).toBeUndefined();
});

it("follows default changes for unassigned targets without moving explicitly assigned rows", () => {
  apply({ replaces: [{ computer: "", rows: [] }] });
  const { initial } = projectListFixture(4, 2);
  apply({ ...initial, groups: initial.groups.slice(0, 2), grouping: { ...initial.grouping, default_project: "p0" } });
  setSelectedKey("\nrun:0");
  const ref = { host: "", id: "run_id:run-2", name: "", known: true };
  expect(findTaskSession()(ref)?.key).toBe("\nrun:2");
  expect(projectSessions()).toHaveLength(3);
  apply({ grouping: { ...initial.grouping, default_project: "p1" } });
  expect(projectSessions()).toHaveLength(1);
  expect(findTaskSession()(ref)).toBeUndefined();
  setSelectedKey("\nrun:1");
  expect(projectSessions()).toHaveLength(3);
  expect(findTaskSession()(ref)?.key).toBe("\nrun:2");
  setSelectedKey(undefined);
});

it("tracks the first and last parent link and roster in a previously flat project", () => {
  const { initial, row } = projectListFixture(130, 2);
  const first = row(0), last = row(128);
  const lead = { ...first, row: { ...first.row, session_id: "lead" } };
  const parent = { machine: "box", name: lead.row.name, session_id: "lead", run_id: "run-0",
    conversation_id: "conv-0", state: "running" };
  apply({ ...initial, machines: [{ computer: "", machine: machineMeta("host", {}, { machine_id: "box" }) }],
    upserts: [lead] });
  const card = (key: string) => listRows().find(r => r.type === "card" && r.id === key);
  expect(hasParents()).toBe(false);
  expect(card("\nrun:128")).not.toHaveProperty("parentKey");
  apply({ upserts: [{ ...last, row: { ...last.row, parent } }] });
  expect(hasParents()).toBe(true);
  expect(card("\nrun:128")).toMatchObject({ parentKey: "\nrun:0", depth: 1 });
  apply({ upserts: [last] });
  expect(hasParents()).toBe(false);
  expect(card("\nrun:128")).not.toHaveProperty("parentKey");
  const sibling = card("\nrun:1");
  const roster = { subagents: { helper: { state: "working" } } };
  apply({ upserts: [{ ...last, row: { ...last.row, ...roster } }] });
  expect(card("\nrun:1")).toBe(sibling);
  expect(listRows().some(r => r.type === "child" && r.child.id === "helper")).toBe(true);
  apply({ upserts: [{ ...last, row: { ...last.row, subagents: { helper: { state: "input" } } } }] });
  expect(listRows().find(r => r.type === "child")).toMatchObject({ child: { state: "attention" } });
  apply({ upserts: [last] });
  expect(listRows().some(r => r.type === "child")).toBe(false);
  expect(card("\nrun:1")).toBe(sibling);
});

it("tracks account and state changes across count blocks without publishing identical totals", () => {
  const { initial, row } = projectListFixture(260, 2);
  apply(initial);
  const choices = pickerCounts();
  apply({ upserts: [row(128, true)] });
  expect(pickerCounts()).toBe(choices);
  expect(choices.project.get("p0")).toBe(130);
  const bound = (i: number) => {
    const next = row(i);
    return { ...next, row: { ...next.row, account_id: "other", status: "paused" } };
  };
  apply({ upserts: [bound(0), bound(128), bound(258), bound(259)] });
  const binding = accountBinding("", "claude", "other");
  expect(pickerCounts().account.get(binding)).toBe(4);
  setProjectFilter(["p0"]);
  expect(pickerCounts().account.get(binding)).toBe(3);
  setAccountFilter([binding]);
  expect(shownSummary().shown).toBe(3);
  expect([...pickerCounts().project.values()]).toEqual([3, 1]);
  setStateFilter("paused");
  apply({ upserts: [row(128)] });
  expect(shownSummary().shown).toBe(2);
  expect(pickerCounts().machine.get("")).toBe(2);
  setStateFilter("all");
  setAccountFilter([]);
  setProjectFilter([]);
});

it("matches a full chooser count across pages, bindings and project moves", () => {
  const { initial, rows } = projectListFixture(576, 3);
  const bound = rows.map((r, i) => ({ ...r, row: { ...r.row, account_id: "acc" + (i % 41) } }));
  const check = (projects: string[], accounts: string[]) => {
    setProjectFilter(projects);
    setAccountFilter(accounts);
    const all = [...membersByGroup().values()].flat();
    const expected = scopeFilters.scopeCounts(all, r => groups[r.key]!.group, { machines: [], projects, accounts }, () => true);
    for (const key of ["machine", "account", "project"] as const) {
      expect([...pickerCounts()[key]]).toEqual([...expected[key]]);
    }
  };
  apply({ ...initial, replaces: [{ computer: "", rows: bound.slice(0, 240) }] });
  check([], []);
  const accounts = [accountBinding("", "claude", "acc4"), accountBinding("", "claude", "acc19")];
  check(["p2", "p0"], accounts);
  apply({ upserts: bound.slice(240), groups: initial.groups.slice(240) });
  check(["p2", "p0"], accounts);
  apply({ groups: [{ ...initial.groups[4], group: "p0", rank: 1 }],
    removes: [{ computer: "", key: "run:19" }], upserts: [rows[250]] });
  check(["p2", "p0"], accounts);
  check(["p1", "p0"], []);
  check([], []);
});

it("reuses unfiltered totals and keeps membership unique as pages arrive", () => {
  const { initial, row } = projectListFixture(6, 2);
  apply({ ...initial, replaces: [{ computer: "", rows: initial.replaces[0].rows.slice(0, 2) }] });
  const tabs = filterCounts(), choices = pickerCounts();
  setProjectFilter(["p0"]);
  expect(filterCounts().all).toBe(1);
  expect(pickerCounts().project).toBe(choices.project);
  setProjectFilter([]);
  expect(filterCounts()).toBe(tabs);
  expect(pickerCounts()).toBe(choices);
  setProjectFilter(["p1"]);
  apply({ upserts: [row(2), row(2), row(3)] });
  expect(filterCounts().all).toBe(2);
  expect(orderedRows().map(r => r.key)).toEqual([0, 1, 2, 3].map(i => "\nrun:" + i));
  apply({ removes: [{ computer: "", key: "run:2" }, { computer: "", key: "run:3" }],
    upserts: [row(3), row(4), row(5), row(4)], groups: initial.groups.slice(3) });
  expect(filterCounts().all).toBe(3);
  setProjectFilter([]);
  expect(orderedRows().map(r => r.key)).toEqual([0, 1, 3, 4, 5].map(i => "\nrun:" + i));
  expect(filterCounts().all).toBe(5);
  expect(pickerCounts().machine.get("")).toBe(5);
});

it("skips rebuilding unfiltered chooser maps on status bursts but recounts changed bindings and filtered rows", () => {
  const { initial, row } = projectListFixture(256, 2);
  apply(initial);
  const choices = pickerCounts();
  const rebuild = vi.spyOn(scopeFilters, "scopeCounts");
  try {
    apply({ upserts: Array.from({ length: 64 }, (_, i) => row(i, true)) });
    expect(filterCounts().working).toBe(64);
    expect(pickerCounts()).toBe(choices);
    expect(rebuild).not.toHaveBeenCalled();
    const changed = row(0, true);
    const binding = accountBinding("", "claude", "first");
    apply({ upserts: [{ ...changed, row: { ...changed.row, account_id: "first" } }] });
    expect(pickerCounts().account.get(binding)).toBe(1);
    expect(rebuild).toHaveBeenCalledOnce();
    setAccountFilter([binding]);
    expect(pickerCounts().machine.get("")).toBe(1);
    apply({ upserts: [{ ...changed, row: { ...changed.row, account_id: "first", account_binding_reported: false } }] });
    expect(pickerCounts().machine.size).toBe(0);
    setAccountFilter([]);
    setStateFilter("active");
    expect(pickerCounts().machine.get("")).toBe(64);
    apply({ upserts: [row(0)] });
    expect(pickerCounts().machine.get("")).toBe(63);
    setStateFilter("all");
    expect(pickerCounts().machine.get("")).toBe(256);
    expect(pickerCounts().account.has(binding)).toBe(false);
    apply({ upserts: [{ ...changed, row: { ...changed.row, account_provider: "codex", account_home: "/synthetic" } }] });
    expect(pickerCounts().account.get(accountBinding("", "codex", "", "/synthetic"))).toBe(1);
  } finally {
    rebuild.mockRestore();
    setAccountFilter([]);
    setStateFilter("all");
  }
});

it("keeps arrival order for tied, interleaved ranks through repeated gap fills", () => {
  const all = Array.from({ length: 2053 }, (_, i) => ({ id: i, rank: (i * 331) % 97 }));
  for (const size of [1, 17, 128, 513]) {
    let rows: typeof all = [];
    for (let from = 0; from < all.length; from += size) {
      const page = all.slice(from, from + size).sort((a, b) => a.rank - b.rank);
      rows = mergeRankedPage(rows, page, row => row.rank);
    }
    const expected = all.slice().sort((a, b) => a.rank - b.rank);
    expect(rows.length).toBe(expected.length);
    expect(rows.every((row, i) => row === expected[i])).toBe(true);
  }
});

it("merges ranked pages stably without reading ranks across a loaded prefix", () => {
  const old = Array.from({ length: 10_000 }, (_, i) => ({ rank: i, id: i }));
  const page = (ranks: number[]) => ranks.map((rank, i) => ({ rank, id: 10_000 + i }));
  for (const added of [[], page([10_000]), page([0, 0, 1, 200, 400, 400]), page([9990, 9998, 9999])]) {
    const expected = old.concat(added).sort((a, b) => a.rank - b.rank);
    const joined = mergeRankedPage(old, added, row => row.rank);
    expect(joined.length).toBe(expected.length);
    expect(joined.every((row, i) => row === expected[i])).toBe(true);
  }
  const added = page(Array.from({ length: 128 }, (_, i) => 9998 + i / 128));
  let reads = 0;
  const joined = mergeRankedPage(old, added, row => { reads++; return row.rank; });
  expect(joined.at(-1)).toBe(old.at(-1));
  expect(joined.at(-2)).toBe(added.at(-1));
  expect(reads).toBeLessThan(270);
  reads = 0;
  const early = page([1, 1, 1.5, 2]);
  const shifted = mergeRankedPage(old, early, row => { reads++; return row.rank; });
  expect(shifted.slice(1, 7)).toEqual([old[1], early[0], early[1], early[2], old[2], early[3]]);
  expect(shifted.at(-1)).toBe(old.at(-1));
  expect(reads).toBeLessThan(60);
});

it("keeps unchanged card blocks across rank gaps, without retaining removed or reordered members", () => {
  setStateFilter("all");
  setProjectFilter([]);
  setSelectedKey(undefined);
  const { initial, row } = projectListFixture(2048, 1);
  apply(initial);
  const key = (i: number) => "\nrun:" + i;
  const card = (i: number) => listRows().find(r => r.id === key(i));
  const middle = card(600), last = card(2020);
  expect(middle?.type).toBe("card");
  expect(last?.type).toBe("card");
  const insert = [32, 1024].map((at, i) => ({
    ...initial.groups[at], key: "run:" + (2048 + i), rank: initial.groups[at].rank - 1,
  }));
  apply({ upserts: [row(2048), row(2049)], groups: insert });
  expect(card(600) === middle).toBe(true);
  expect(card(2020) === last).toBe(true);
  expect(filterCounts().all).toBe(2050);
  apply({ upserts: [row(600, true)] });
  expect(shownSummary().working).toBe(1);
  expect(card(600) === middle).toBe(true);
  apply({ removes: [{ computer: "", key: "run:2048" }], groups: [
    { ...initial.groups[601], rank: initial.groups[600].rank - 1 },
  ] });
  expect(card(2048)).toBeUndefined();
  expect(card(2020) === last).toBe(true);
  const expected = groupMembers(catalog.order, catalog.rows, groups, defaultProject());
  expect(listRows().filter(r => r.type === "card").map(r => r.id))
    .toEqual(expected.get("p0")!.map(s => s.key));
  expect(filterCounts().all).toBe(2049);
  expect(shownSummary().working).toBe(1);
});

it("extends only affected projects and keeps stable ranks and task order across coalesced pages", () => {
  setProjectFilter([]);
  setSelectedKey(undefined);
  const { initial, row, rows } = projectListFixture(210, 3);
  const check = () => {
    const expected = groupMembers(catalog.order, catalog.rows, groups, defaultProject());
    const keys = (map: Map<string, { key: string }[]>) => Array.from(map, ([id, members]) => [id, members.map(r => r.key)]);
    expect(keys(membersByGroup())).toEqual(keys(expected));
    expect(orderedRows().map(r => r.key)).toEqual([...catalog.order]);
    expect(filterCounts().all).toBe(catalog.order.length);
    expect(shownSummary().shown).toBe(catalog.order.length);
    expect(listRows().filter(r => r.type === "card").map(r => r.id))
      .toEqual(initial.grouping.headers.flatMap(h => expected.get(h.id)?.map(s => s.key) ?? []));
  };
  apply({ ...initial, replaces: [{ computer: "", rows: rows.slice(0, 192) }], groups: initial.groups.slice(0, 192) });
  setSelectedKey("\nrun:0");
  const original = listRows(), oldTargets = projectSessions();
  const other = membersByGroup().get("p1");
  const card = (i: number) => listRows().find(r => r.id === "\nrun:" + i);
  const first = card(0), sibling = card(1);
  apply({ upserts: [row(192)], groups: [initial.groups[192]] });
  check();
  expect(card(0)).toBe(first);
  expect(card(1)).toBe(sibling);
  expect(membersByGroup().get("p1") === other).toBe(true);
  expect(original.length).toBe(195);
  expect(oldTargets.length).toBe(64);
  expect(projectSessions().length).toBe(65);
  apply({ upserts: [row(195), row(198)], groups: [195, 198].map(i => ({ ...initial.groups[i], rank: 1024 })) });
  check();
  expect(membersByGroup().get("p0")!.slice(0, 3).map(s => s.key)).toEqual(["\nrun:0", "\nrun:195", "\nrun:198"]);
  expect(projectSessions().at(-3)?.key).toBe("\nrun:192");
  apply({ upserts: [row(201)], groups: [initial.groups[201], { ...initial.groups[3], group: "p2" }] });
  check();
  expect(card(1)).toBe(sibling);
  batch(() => {
    apply({ upserts: [row(204)], groups: [initial.groups[204]] });
    apply({ upserts: [row(207)], groups: [initial.groups[207]] });
  });
  check();
  apply({ removes: [{ computer: "", key: "run:0" }], upserts: [row(208)], groups: [initial.groups[208]] });
  check();
  setSelectedKey(undefined);
});

it("counts hidden blocks of a filtered project and preserves collapse on append", () => {
  const { initial, row } = projectListFixture(130, 2);
  apply({ ...initial, upserts: [row(0, true), row(128, true)] });
  setStateFilter("active");
  setProjectFilter(["p0"]);
  expect(listRows()[0]).toMatchObject({ type: "header", total: 2, working: 2 });
  const collapsed = { ...initial.grouping, headers: initial.grouping.headers.map(h => ({ ...h, collapsed: true })) };
  apply({ grouping: collapsed });
  apply({ upserts: [row(130, true)], groups: [{ computer: "", key: "run:130", group: "p0", rank: 100000 }] });
  expect(listRows()).toHaveLength(1);
  expect(listRows()[0]).toMatchObject({ type: "header", total: 3, working: 3, collapsed: true });
  expect(shownSummary().shown).toBe(0);
  setStateFilter("all");
  setProjectFilter([]);
  apply({ grouping: initial.grouping });
  expect(shownSummary().shown).toBe(131);
});

it("retains unrelated task and card lists when moving a project's first arrival", () => {
  apply({ replaces: [{ computer: "", rows: [] }] });
  const { initial } = projectListFixture(12, 3);
  apply(initial);
  setSelectedKey("\nrun:2");
  const targets = projectSessions(), members = membersByGroup().get("p2");
  apply({ groups: [{ ...initial.groups[0], group: "p1" }] });
  expect([...membersByGroup().keys()]).toEqual(["p1", "p2", "p0"]);
  expect(membersByGroup().get("p2") === members).toBe(true);
  expect(projectSessions() === targets).toBe(true);
  setSelectedKey("\nrun:0");
  expect(projectSessions().map(row => row.key)).toEqual([0, 1, 4, 7, 10].map(i => "\nrun:" + i));
  apply({ groups: [{ ...initial.groups[1], rank: 0 }] });
  expect(membersByGroup().get("p1")?.[0].key).toBe("\nrun:1");
  expect(projectSessions()[0].key).toBe("\nrun:0");
  batch(() => {
    apply({ groups: [{ ...initial.groups[0], group: "p2" }] });
    apply({ groups: [initial.groups[1]] });
  });
  expect([...membersByGroup().keys()]).toEqual(["p2", "p1", "p0"]);
  expect(projectSessions().map(row => row.key)).toEqual([0, 2, 5, 8, 11].map(i => "\nrun:" + i));
  setSelectedKey(undefined);
});

it("uses the previously observed default for an unassigned row moved in a batch", () => {
  const { initial } = projectListFixture(6, 3);
  apply({ replaces: [{ computer: "", rows: [] }] });
  const grouping = { ...initial.grouping, default_project: "p0" };
  apply({ ...initial, grouping, groups: initial.groups.slice(1) });
  expect(membersByGroup().get("p0")).toHaveLength(2);
  batch(() => {
    apply({ grouping: { ...grouping, default_project: "p2" }, groups: [{ ...initial.groups[0], group: "p1" }] });
    apply({ grouping });
  });
  expect(membersByGroup().get("p0")).toHaveLength(1);
  expect(membersByGroup().get("p1")).toHaveLength(3);
  expect(shownSummary().shown).toBe(6);
});

it("matches a full card summary across pages, scope changes and project removal", () => {
  const { initial, row, rows } = projectListFixture(540, 2);
  apply({ replaces: [{ computer: "", rows: [] }] });
  const check = () => expect(shownSummary()).toEqual(summarize(listRows(), s => computerFresh(s.computer)));
  apply({ ...initial, replaces: [{ computer: "", rows: rows.slice(0, 512) }] });
  apply({ upserts: rows.slice(512), groups: initial.groups.slice(512) });
  const before = listRows(), asking = row(518);
  apply({ upserts: [row(0, true), row(536, true), row(537, true),
    { ...asking, row: { ...asking.row, needs_attention: true, needs_action: true } }] });
  expect(listRows()).toBe(before);
  expect(shownSummary()).toEqual({ shown: 540, working: 3, attention: 1 });
  expect(listRows()[0]).toMatchObject({ type: "header", total: 270, working: 2 });
  setProjectFilter(["p0"]);
  expect(filterCounts().working).toBe(2);
  for (const filter of ["active", "attention", "all"] as const) {
    setStateFilter(filter);
    check();
  }
  setMachineFilter(["other"]);
  expect(filterCounts().all).toBe(0);
  check();
  setMachineFilter([]);
  apply({ computers: [{ computer: "", status: "reconnecting", attempt: 1 }] });
  check();
  apply({ computers: initial.computers });
  check();
  setProjectFilter([]);
  apply({ removes: rows.filter((_, i) => i % 2 === 0).map(({ computer, key }) => ({ computer, key })) });
  expect(shownSummary().shown).toBe(270);
  check();
  apply({ upserts: [row(0, true)], groups: [initial.groups[0]] });
  expect(shownSummary()).toEqual({ shown: 271, working: 2, attention: 0 });
  check();
});

it("recounts the last project across removal and reinsertion beyond a full group block", () => {
  const { initial, row } = projectListFixture(130, 130);
  apply({ replaces: [{ computer: "", rows: [] }] });
  apply(initial);
  const check = (shown: number, working: number) => {
    expect(shownSummary()).toEqual({ shown, working, attention: 0 });
    expect(filterCounts()).toMatchObject({ all: shown, working });
  };
  apply({ upserts: [row(0, true), row(64, true), row(129, true)] });
  check(130, 3);
  setProjectFilter(["p129"]);
  check(1, 1);
  apply({ removes: [{ computer: "", key: "run:64" }] });
  check(1, 1);
  setProjectFilter([]);
  check(129, 2);
  apply({ upserts: [row(64, true), row(129)], groups: [initial.groups[64]] });
  check(130, 2);
  apply({ upserts: [row(64)] });
  check(130, 1);
});

it("retains a linked project across other pages but rechecks late and replaced parents", () => {
  const { initial, row } = projectListFixture(6, 2);
  const lead = row(0), last = row(4);
  const parent = { machine: "box", name: lead.row.name, session_id: "lead", run_id: "run-0",
    conversation_id: "conv-0", state: "running" };
  const child = { ...last, row: { ...last.row, parent } };
  const identified = { ...lead, row: { ...lead.row, session_id: "lead" } };
  const machine = (id: string) => [{ computer: "", machine: machineMeta("host", {}, { machine_id: id }) }];
  const card = () => listRows().find(r => r.type === "card" && r.id === "\nrun:4");
  apply({ replaces: [{ computer: "", rows: [] }] });
  apply({ ...initial, machines: machine("box"), upserts: [child, identified] });
  const first = card();
  expect(first).toMatchObject({ parentKey: "\nrun:0", depth: 1 });
  apply({ upserts: [row(7)], groups: [{ computer: "", key: "run:7", group: "p1", rank: 4096 }] });
  expect(card()).toBe(first);
  // A later matching identity on the same machine wins even in another project.
  const other = row(9);
  apply({ upserts: [{ ...other, row: { ...other.row, session_id: "lead" } }],
    groups: [{ computer: "", key: "run:9", group: "p1", rank: 5120 }] });
  expect(card()).toMatchObject({ fromParent: { key: "\nrun:9" } });
  apply({ removes: [{ computer: "", key: "run:9" }] });
  expect(card()).toMatchObject({ parentKey: "\nrun:0", depth: 1 });
  apply({ machines: machine("another") });
  expect(card()).toMatchObject({ fromParent: { key: undefined } });
  apply({ machines: machine("box") });
  expect(card()).toMatchObject({ parentKey: "\nrun:0" });
  apply({ upserts: [{ ...child, row: { ...child.row, parent: { ...parent, session_id: "future" } } }] });
  expect(card()).toMatchObject({ fromParent: { key: undefined } });
  apply({ upserts: [{ ...identified, row: { ...identified.row, session_id: "future" } }] });
  expect(card()).toMatchObject({ parentKey: "\nrun:0" });
});

function treeFixture() {
  const { initial, row, rows } = projectListFixture(96, 2);
  const key = (n: number) => "\nrun:" + n;
  const named = (n: number, working = false) => {
    const item = row(n, working);
    return { ...item, row: { ...item.row, session_id: "s" + n } };
  };
  const child = (n: number, parent: number, working = false) => {
    const item = named(n, working);
    return { ...item, row: { ...item.row, parent: { machine: "box", name: row(parent).row.name,
      session_id: "s" + parent, run_id: "run-" + parent, conversation_id: "conv-" + parent, state: "running" } } };
  };
  const card = (n: number) => listRows().find(r => r.type === "card" && r.id === key(n));
  const shape = (rs: Row[]) => rs.map(r => r.type === "header" ? [r.id, r.total, r.working, r.attention, r.unread]
    : r.type === "card" ? [r.id, r.depth ?? 0, r.parentKey, r.lastChild, r.team, r.compactRow, r.fromParent] : r.id);
  const check = () => {
    expect(shape(listRows())).toEqual(shape(rowsAllOpen()));
    expect(shownSummary()).toEqual(summarize(listRows(), s => computerFresh(s.computer)));
  };
  return { initial, row, rows, key, named, child, card, check };
}

it("keeps a short tree when pages extend its own block, including a parent arriving after the child", () => {
  const { initial, key, named, child, card, check } = treeFixture();
  apply({ replaces: [{ computer: "", rows: [] }] });
  apply({ ...initial, machines: [{ computer: "", machine: machineMeta("host", {}, { machine_id: "box" }) }],
    replaces: [{ computer: "", rows: [child(0, 4), named(2)] }] });
  expect(card(0)).toMatchObject({ fromParent: { key: undefined } });
  apply({ upserts: [named(4)] });
  check();
  const first = card(0), lead = card(4);
  expect(first).toMatchObject({ parentKey: key(4), lastChild: true });
  for (let i = 6; i < 80; i += 4) {
    apply({ upserts: [named(i), named(i + 2)], groups: [initial.groups[i], initial.groups[i + 2]] });
    expect(card(0)).toBe(first);
    expect(card(4)).toBe(lead);
    check();
  }
  // Both ends can move within an existing block, without changing membership.
  apply({ upserts: [child(0, 4, true), child(12, 4)] });
  check();
  expect(card(4)).toMatchObject({ team: { total: 2, working: 1 } });
  expect(card(0)).toMatchObject({ lastChild: false });
  apply({ groups: [{ ...initial.groups[12], rank: 0 }] });
  expect(card(0)).toMatchObject({ lastChild: true });
  check();
  apply({ upserts: [child(0, 78), named(12)] });
  check();
  expect(card(0)).toMatchObject({ parentKey: key(78) });
  apply({ removes: Array.from({ length: 36 }, (_, i) => ({ computer: "", key: "run:" + (8 + 2 * i) })) });
  check();
  expect(card(0)).toMatchObject({ fromParent: { key: undefined } });
});

it("keeps a completed tree across pages and falls back when a link crosses the boundary", () => {
  const { initial, row, rows, key, named, child, card, check } = treeFixture();
  apply({ replaces: [{ computer: "", rows: [] }] });
  apply({ ...initial, machines: [{ computer: "", machine: machineMeta("host", {}, { machine_id: "box" }) }],
    replaces: [{ computer: "", rows: rows.slice(0, 32) }], upserts: [named(0), child(4, 0)] });
  check();
  apply({ upserts: rows.slice(32, 64), groups: initial.groups.slice(32, 64) });
  const first = card(0);
  expect(first).toMatchObject({ team: { total: 1 } });
  check();
  apply({ upserts: rows.slice(64), groups: initial.groups.slice(64) });
  expect(card(0)).toBe(first);
  check();
  setCompactRows(key(4), true);
  setCompactRows(key(70), true);
  apply({ upserts: [row(70, true)] });
  check();
  setTeamCollapsed(key(0), true);
  expect(card(4)).toBeUndefined();
  expect(shownSummary().shown).toBe(95);
  setTeamCollapsed(key(0), false);
  check();
  apply({ upserts: [child(4, 70), named(70)] });
  expect(card(4)).toMatchObject({ parentKey: key(70) });
  check();
  apply({ upserts: [child(70, 0)] });
  expect(card(4)).toMatchObject({ depth: 2 });
  check();
  apply({ upserts: [child(4, 0), named(70)] });
  apply({ groups: [{ ...initial.groups[0], group: "p1" }] });
  check();
  apply({ groups: [initial.groups[0]] });
  apply({ upserts: [child(74, 0)] });
  expect(card(0)).toMatchObject({ team: { total: 2 } });
  check();
  apply({ upserts: [row(74)] });
  setStateFilter("active");
  check();
  setStateFilter("all");
  setCompactRows(key(4), false);
  setCompactRows(key(70), false);
  check();
  apply({ replaces: [{ computer: "", rows: [] }] });
  expect(shownSummary().shown).toBe(0);
});
