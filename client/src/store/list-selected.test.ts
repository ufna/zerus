import { batch, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { bindActivity } from "./actions";
import { applyBatch } from "./catalog";
import { applyGrouping } from "./organization";
import { projectListFixture } from "./projectListFixture";
import { setCompactRows, setProjectFilter, setSelectedKey, setStateFilter } from "./ui";
import { emptyBatch, type Batch } from "../types";
import { listParts, listRows, rowsAllOpen, shownSummary } from "../ui/sessions/model";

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
