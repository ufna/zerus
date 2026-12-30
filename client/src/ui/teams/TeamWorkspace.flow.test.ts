// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { TeamWorkspace } from "./TeamTab";
import { workspaceLayoutView } from "./fixtures/layout";
import { teamPlanPreferences } from "../../store/teamPlan";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.(); document.body.replaceChildren();
  vi.unstubAllGlobals();
});

function mount(plan: boolean) {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const first = workspaceLayoutView();
  first.bar.id = plan ? "planned" : "queue";
  first.settings!.queue = !plan;
  first.bar.counts.cards = 3;
  const rows = first.groups.flatMap(g => g.cards);
  const [a, b, c] = rows;
  for (const [i, row] of rows.entries()) {
    row.phase = plan ? (i === 2 ? 2 : 1) : 0;
    row.layer = i === 1 ? 1 : 0;
    row.deps = i === 1 ? [{ node: a.node }] : [];
    row.stages = [];
  }
  teamPlanPreferences.update(first.bar.id, { mode: undefined, groupPhases: false });
  const [view, update] = createSignal(first);
  const host = document.createElement("div");
  document.body.append(host);
  const onAction = vi.fn();
  dispose = render(() => createComponent(TeamWorkspace, {
    get view() { return view(); }, busy: false, failure: null,
    onAction, onPage: vi.fn(), onAddTask: vi.fn(),
  }), host);
  const click = (sel: string) => host.querySelector<HTMLButtonElement>(sel)!.click();
  return { host, view, update, onAction, a, b, c, click };
}

it("keeps the selected dependency chain and graph viewport when snapshots arrive", () => {
  const { host, view, update, onAction, a, b, c, click } = mount(true);
  expect(host.querySelector("[data-team-graph]")).not.toBeNull();
  const selector = `[data-plan-task="${b.node}"] .team-plan-card`;
  const button = host.querySelector(selector);
  const scroll = host.querySelector(".team-plan-scroll")!;
  click(selector);
  expect(host.querySelector(`[data-plan-task="${a.node}"]`)?.classList.contains("dim")).toBe(false);
  expect(host.querySelector(`[data-plan-task="${c.node}"]`)?.classList.contains("dim")).toBe(true);
  const next = structuredClone(view()); next.revision++;
  next.groups.flatMap(g => g.cards).find(t => t.node === b.node)!.title = "Renamed";
  update(next);
  expect(host.querySelector(selector)).toBe(button);
  expect(button?.textContent).toContain("Renamed");
  expect(host.querySelector(".team-plan-scroll")).toBe(scroll);
  expect(host.querySelectorAll(".team-plan-edge.trail")).toHaveLength(1);
  const removed = structuredClone(next);
  for (const g of removed.groups) g.cards = g.cards.filter(t => t.node === c.node);
  update(removed);
  expect(host.querySelectorAll("[data-plan-task]")).toHaveLength(1);
  expect(onAction).not.toHaveBeenCalled();
});

it("starts a queue on the board, filters in place and retains an explicit mode per team", () => {
  const { host, view, update, onAction, a, click } = mount(false);
  expect(host.querySelector('[data-team-drawer="cards"] .team-needs-count')?.textContent).toBe("3");
  const input = host.querySelector<HTMLInputElement>(".team-board-tools input")!;
  input.focus(); input.value = "#" + a.node; input.dispatchEvent(new Event("input", { bubbles: true }));
  const card = host.querySelector(".team-task-card");
  expect(host.querySelectorAll(".team-task-card")).toHaveLength(1);
  const next = structuredClone(view()); next.revision++; update(next);
  expect(document.activeElement).toBe(input);
  expect(host.querySelector(".team-task-card")).toBe(card);
  click("[data-team-graph-mode]");
  expect(teamPlanPreferences.get(view().bar.id).mode).toBe("graph");
  expect(teamPlanPreferences.get("unrelated").mode).toBeUndefined();
  expect(onAction).not.toHaveBeenCalled();
});

it("keeps the task in its pipeline lane after a new holder takes over", () => {
  const { host, view, update, onAction, a, click } = mount(false);
  click("[data-team-lanes-mode]");
  const toggle = [...host.querySelectorAll<HTMLButtonElement>(".team-lanes button")].find(b => b.textContent === "By pipeline")!;
  toggle.click();
  const selector = `[data-lane-task="${a.node}"]`;
  const button = host.querySelector(selector);
  expect(button?.closest("[data-lane-key]")?.getAttribute("data-lane-key")).toBe("pipeline:" + a.pipeline);
  const next = structuredClone(view()); next.revision++;
  next.groups.flatMap(g => g.cards).find(t => t.node === a.node)!.holder = "m3";
  update(next);
  expect(host.querySelector(selector)).toBe(button);
  expect(button?.textContent).toContain("m3");
  expect(onAction).not.toHaveBeenCalled();
});
