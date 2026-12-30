import { batch, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { bindActivity } from "./actions";
import { applyBatch } from "./catalog";
import { applyGrouping } from "./organization";
import { projectListFixture } from "./projectListFixture";
import { setCompactRows, setProjectFilter, setSelectedKey, setStateFilter } from "./ui";
import { emptyBatch, type Batch } from "../types";
import { listLayout } from "../ui/sessions/list-layout";
import { revealTail } from "../ui/sessions/reveal-tail";
import { holdRevealTail, listParts, listRows, rowsAllOpen, shownSummary } from "../ui/sessions/model";

vi.hoisted(() => { vi.stubGlobal("location", new URL("http://localhost/")); });

function apply(part: Partial<Batch>) {
  const b = { ...emptyBatch(), ...part };
  batch(() => { applyBatch(b); applyGrouping(b); });
}

it.each([false, true])("reuses completed blocks without headings and follows new ranks and filters (loaded %s)", loaded => {
  const { initial, row, rows } = projectListFixture(513, 1);
  const grouping = { ...initial.grouping, loaded, default_project: "p0",
    headers: loaded ? [{ ...initial.grouping.headers[0], collapsed: true }] : [] };
  const ids = () => listRows().map(r => r.id);
  setSelectedKey(undefined);
  setStateFilter("all");
  apply({ replaces: [{ computer: "", rows: [] }] });
  apply({ grouping, computers: initial.computers, upserts: rows.slice(0, 256), groups: loaded ? initial.groups.slice(0, 256) : [] });
  setSelectedKey("\nrun:0");
  const first = listRows()[0], block = listParts(listRows()).find(part => part.includes(first));
  apply({ upserts: rows.slice(256, 512), groups: loaded ? initial.groups.slice(256, 512) : [] });
  expect(listRows()[0]).toBe(first);
  expect(listParts(listRows()).includes(block!)).toBe(true);
  expect(ids()).toEqual(rows.slice(0, 512).map(r => "\n" + r.key));
  apply({ upserts: [row(512, true)], groups: [{ ...initial.groups[512], rank: 0 }] });
  expect(ids()[0]).toBe("\nrun:512");
  expect(shownSummary()).toEqual({ shown: 513, working: 1, attention: 0 });
  setCompactRows("\nrun:0", true);
  expect(listRows()[1]).toMatchObject({ id: "\nrun:0", compactRow: true });
  setCompactRows("\nrun:0", false);
  setStateFilter("active");
  expect(ids()).toEqual(["\nrun:512"]);
  setProjectFilter(["other"]);
  expect(shownSummary().shown).toBe(0);
  setProjectFilter([]);
  setStateFilter("all");
  apply({ grouping: initial.grouping, groups: initial.groups });
  expect(ids()).toEqual(rowsAllOpen().map(r => r.id));
  expect(listRows()[0]).toMatchObject({ type: "header", total: 513 });
  setSelectedKey(undefined);
});

it.each([1, 3])("keeps list structure when selected Activity has no children (%i headers)", count => {
  const { initial, row } = projectListFixture(512, Math.max(1, count - 1));
  const id = "\nrun:0";
  const [summary, publish] = createSignal<Record<string, unknown>>();
  bindActivity({ target: () => ({ id }), summary, loaded: () => true, ended: () => false, error: () => undefined });
  setStateFilter("all");
  setSelectedKey(undefined);
  apply({ ...initial, grouping: { ...initial.grouping, headers: initial.grouping.headers.slice(0, count) } });
  const rows = listRows();
  const inspection = (time: number, subagents = {}) =>
    publish({ conversation_id: "conv-0", last_event_at: time, subagents });
  const update = (time: number, subagents = {}) => {
    const first = row(0, true);
    apply({ upserts: [{ ...first, row: { ...first.row, updated_at: time, subagents } }] });
  };
  setSelectedKey(id);
  inspection(1);
  update(2);
  inspection(2);
  expect(listRows() === rows).toBe(true);
  expect(shownSummary().working).toBe(1);

  const child = { helper: { state: "working" } };
  const shown = () => listRows().some(r => r.type === "child" && r.child.id === "helper");
  inspection(3, child);
  expect(shown()).toBe(true);
  update(4);
  expect(shown()).toBe(false);
  update(5, child);
  expect(shown()).toBe(true);
  inspection(5);
  expect(shown()).toBe(false);
  setSelectedKey(undefined);
  expect(shown()).toBe(true);
  update(6);
  expect(shown()).toBe(false);
  // No top-level scalar changes on these two catalog updates.
  update(6, child);
  expect(shown()).toBe(true);
  update(6);
  expect(shown()).toBe(false);
});

it.each(["live", "scroll", "filter", "selection", "compact", "rank", "remove", "move"])("keeps live neighbours at a growing project boundary until %s", reason => {
  const { initial, row } = projectListFixture(1650, 2);
  const target = "\nrun:1";
  const ids = () => listRows().map(r => r.id);
  const natural = () => rowsAllOpen().map(r => r.id);
  const computer = { computer: "", status: "reconnecting", attempt: 0 };
  const page = (start: number, end: number) => ({
    upserts: initial.replaces[0].rows.slice(start, end).filter((_, i) => i % 2 === 0),
    groups: initial.groups.slice(start, end).filter((_, i) => i % 2 === 0),
  });
  setStateFilter("all");
  setSelectedKey(undefined);
  apply({ replaces: [{ computer: "", rows: [] }] });
  const first = page(0, 1036);
  apply({ ...initial, computers: [computer],
    replaces: [{ computer: "", rows: [...first.upserts, initial.replaces[0].rows[1]] }],
    groups: [...first.groups, initial.groups[1]] });
  setSelectedKey(target);
  const parts = listParts(), layout = listLayout(false)(parts);
  const index = layout.get(target)!;
  const anchor = revealTail(layout, parts, index, layout.start(index + 1) - 800)!;
  expect(anchor.ids.length).toBeLessThanOrEqual(24);
  holdRevealTail(anchor);
  const before = ids().slice(-16);
  apply(page(1036, 1580));
  expect(ids().slice(-16)).toEqual(before);
  expect(ids().sort()).toEqual(natural().sort());
  expect(listParts().flat()).toEqual(listRows());
  expect(listParts()[1]).toBe(parts[1]);
  apply({ upserts: [row(1034, true)] });
  expect(listRows().find(r => r.id === "\nrun:1034")).toMatchObject({ session: { status: "working" } });
  expect(shownSummary().shown).toBe(791);
  apply(page(1580, 1650));
  expect(ids().slice(-16)).toEqual(before);
  if (reason === "live") { apply({ computers: initial.computers }); expect(shownSummary().working).toBe(1); }
  if (reason === "scroll") holdRevealTail();
  if (reason === "filter") { setProjectFilter(["p1"]); setProjectFilter([]); }
  if (reason === "selection") { setSelectedKey("\nrun:0"); setSelectedKey(target); }
  if (reason === "compact") { setCompactRows("\nrun:1034", true); setCompactRows("\nrun:1034", false); }
  if (reason === "remove") apply({ removes: [{ computer: "", key: initial.groups[1034].key }] });
  if (reason === "move") apply({ groups: [{ ...initial.groups[1], group: "ungrouped" }] });
  if (reason === "rank") apply({ groups: [{ ...initial.groups[1034], rank: 1 }] });
  expect(ids()).toEqual(natural());
  expect(ids().slice(-16)).not.toEqual(before);
  holdRevealTail();
  setSelectedKey(undefined);
});
