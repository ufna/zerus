// @vitest-environment happy-dom
import { batch, createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { SessionList } from "./SessionList";
import { useSessionViewport } from "./list-viewport.testing";
import { applyBatch, catalogFilling, computerConnected } from "../../store/catalog";
import { applyGrouping } from "../../store/organization";
import { projectListFixture } from "../../store/projectListFixture";
import { revealRow, selectedKey, setPage, setSelectedKey, setStateFilter, setStripMode } from "../../store/ui";
import { emptyBatch, type Batch } from "../../types";
import { listRows, rowsAllOpen } from "./model";

vi.mock("../../bridge", async (original) => ({ ...await original<object>(), gitRows: vi.fn().mockResolvedValue(undefined) }));
useSessionViewport();

function apply(part: Partial<Batch>) {
  const b = { ...emptyBatch(), ...part };
  batch(() => { applyBatch(b); applyGrouping(b); });
}

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  setSelectedKey(undefined);
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

it.each(["scroll", "live", "click", "keyboard", "disconnect"])("keeps the reveal through pages and returns to ranked order on %s", async reason => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  setPage("sessions");
  setStripMode(false);
  setStateFilter("all");
  const { initial, rows } = projectListFixture(600, 2);
  const target = "\nrun:1", neighbour = "\nrun:98";
  const page = (start: number, end: number) => ({
    upserts: rows.slice(start, end).filter((_, i) => i % 2 === 0),
    groups: initial.groups.slice(start, end).filter((_, i) => i % 2 === 0),
  });
  // The native priority window can deliver the last cards before
  // the earlier positions in their project. Fill both gaps at once.
  const first = page(50, 100);
  apply({ ...initial, replaces: [{ computer: "", rows: [...first.upserts, rows[1]] }],
    groups: [...first.groups, initial.groups[1]], computers: [{ computer: "", status: "live", catalog_pending: true, attempt: 0 }] });
  expect(computerConnected("")).toBe(true);
  expect(catalogFilling("")).toBe(true);
  const host = document.createElement("div");
  document.body.append(host);
  dispose = render(() => createComponent(SessionList, {}), host);
  const list = host.querySelector<HTMLElement>(".sp-scroll")!;
  const node = (key: string) => [...list.querySelectorAll<HTMLElement>(".vrow")].find(el => el.dataset.key === key);
  setSelectedKey(target);
  revealRow(target);
  await new Promise(resolve => requestAnimationFrame(resolve));
  const held = node(neighbour);
  expect(held).toBeDefined();
  const measure = vi.spyOn(held!, "getBoundingClientRect");
  const top = list.scrollTop;
  const early = page(0, 50), late = page(100, 400);
  apply({ upserts: [...early.upserts, ...late.upserts], groups: [...early.groups, ...late.groups] });
  list.dispatchEvent(new Event("scroll"));
  apply(page(400, 600));
  expect(node(neighbour) === held).toBe(true);
  expect(list.scrollTop).toBe(top + 275 * 94);
  expect(measure).not.toHaveBeenCalled();
  measure.mockRestore();
  if (reason === "live") {
    apply({ computers: initial.computers });
    expect(computerConnected("")).toBe(true);
    expect(catalogFilling("")).toBe(false);
  }
  if (reason === "disconnect") apply({ computers: [{ computer: "", status: "reconnecting", attempt: 1 }] });
  if (reason === "scroll") {
    list.scrollTop -= 60;
    list.dispatchEvent(new Event("scroll"));
    expect(list.scrollTop).toBe(top + 275 * 94 - 60);
  }
  if (reason === "click") held!.querySelector<HTMLElement>(".rowhit")!.click();
  if (reason === "keyboard") list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
  const picked = reason === "click" || reason === "keyboard";
  expect(selectedKey()).toBe(picked ? neighbour : target);
  if (picked) expect(list.scrollTop).toBe(top + 25 * 94);
  expect(listRows().map(r => r.id)).toEqual(rowsAllOpen().map(r => r.id));
  expect(node(picked ? neighbour : target)).toBeDefined();
});
