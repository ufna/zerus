// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { restoreSettings, setSetting, settingsReady } from "../../store/settings";
import { inspectorCards } from "./inspector-cards";
import { sessionGoal, sessionPlan } from "./inspector-data";

let dispose: (() => void) | undefined;
beforeEach(async () => { await settingsReady; });
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  restoreSettings();
  vi.useRealTimers();
});

it("owns a single loop clock and revokes an old handoff even if the same job returns", async () => {
  vi.useFakeTimers();
  const toggle = (on: boolean) => setSetting("extensions/session.claude-loops", on, { persist: false });
  await toggle(false);
  const deadline = Date.now() / 1000 + 5;
  const jobs = vi.fn((now: number) => now < deadline
    ? [{ id: "abcef012", mode: "dynamic_wakeup" as const, scope: "one", nextAt: deadline }] : []);
  const handoff = vi.fn();
  const host = document.body.appendChild(document.createElement("div"));
  const button = () => host.querySelector<HTMLButtonElement>("#icard-plan-claude-loops button");
  const timers = vi.getTimerCount();
  dispose = render(() => createComponent(inspectorCards.loops, { jobs, available: true, handoff }), host);
  expect(button()).toBeNull();
  expect(jobs).not.toHaveBeenCalled();
  expect(vi.getTimerCount()).toBe(timers);
  await toggle(true);
  const stale = button()!;
  expect(stale).toBeTruthy();
  expect(vi.getTimerCount()).toBe(timers + 1);
  vi.advanceTimersByTime(1000);
  expect(jobs).toHaveBeenCalledOnce();
  await toggle(false);
  expect(button()).toBeNull();
  expect(vi.getTimerCount()).toBe(timers);
  vi.advanceTimersByTime(3000);
  expect(jobs).toHaveBeenCalledOnce();
  await toggle(true);
  document.body.append(stale);
  stale.click();
  expect(handoff).not.toHaveBeenCalled();
  button()!.click();
  expect(handoff).toHaveBeenCalledExactlyOnceWith("abcef012");
  vi.advanceTimersByTime(1000);
  expect(button()).toBeNull();
  expect(vi.getTimerCount()).toBe(timers);
  dispose();
  dispose = undefined;
  expect(vi.getTimerCount()).toBe(timers);
});

it("does not compute a hidden request breakdown and restores from the latest projection", async () => {
  const toggle = (on: boolean) => setSetting("extensions/session.usage-breakdown", on, { persist: false });
  await toggle(false);
  const [requests, update] = createSignal(11);
  const read = vi.fn(() => ({ usage_by_trigger: { user_input: { requests: requests() } } }));
  const host = document.body.appendChild(document.createElement("div"));
  dispose = render(() => createComponent(inspectorCards.usage, { get usage() { return read(); } }), host);
  expect(read).not.toHaveBeenCalled();
  await toggle(true);
  expect(host.querySelector(".usage td:nth-child(2)")?.textContent).toBe("11");
  await toggle(false);
  read.mockClear();
  update(15);
  expect(read).not.toHaveBeenCalled();
  expect(host.textContent).toBe("");
  await toggle(true);
  expect(host.querySelector(".usage td:nth-child(2)")?.textContent).toBe("15");
});

it("reads the goal and recorded tasks independently only while their cards are enabled", async () => {
  const toggle = (id: "goal" | "plan", on: boolean) => setSetting(`extensions/session.${id}`, on, { persist: false });
  await toggle("goal", false);
  await toggle("plan", false);
  const [snapshot, update] = createSignal<unknown>();
  const readGoal = vi.fn(() => sessionGoal(snapshot()));
  const readPlan = vi.fn(() => sessionPlan(snapshot()));
  const host = document.body.appendChild(document.createElement("div"));
  dispose = render(() => [
    createComponent(inspectorCards.goal, { read: readGoal }),
    createComponent(inspectorCards.plan, { read: readPlan }),
  ], host);
  expect(readGoal).not.toHaveBeenCalled();
  expect(readPlan).not.toHaveBeenCalled();
  await toggle("goal", true);
  expect(readGoal).toHaveBeenCalledOnce();
  expect(host.querySelector(".icard")).toBeNull();
  const snapshotFor = (title: string) => ({
    goal: { objective: title, status: "active", completion_criterion: "Checks pass" },
    task_lists: { main: { items: [
      { title: "Build", status: "completed" }, { title, status: "in_progress" }, { title: "Ship" },
    ] } },
  });
  update(snapshotFor("First"));
  expect(host.querySelector(".icard-text")?.textContent).toBe("First");
  expect(host.textContent).toContain("Pursuing goal");
  expect(host.textContent).toContain("Reported by the agent. Completion: Checks pass");
  expect(readPlan).not.toHaveBeenCalled();
  await toggle("plan", true);
  expect(readPlan).toHaveBeenCalledOnce();
  expect(host.textContent).toContain("1 of 3 completed (last recorded)");
  expect([...host.querySelectorAll(".irow-label")].map(label => label.textContent)).toEqual(["Done", "In progress", "To do"]);
  await toggle("goal", false);
  readGoal.mockClear();
  update(snapshotFor("Second"));
  expect(readGoal).not.toHaveBeenCalled();
  expect(host.querySelector("#icard-plan-goal")).toBeNull();
  expect(host.querySelector("#icard-plan-tasks")?.textContent).toContain("Second");
  await toggle("plan", false);
  readPlan.mockClear();
  update(snapshotFor("Latest"));
  expect(readGoal).not.toHaveBeenCalled();
  expect(readPlan).not.toHaveBeenCalled();
  expect(host.querySelector(".icard")).toBeNull();
  await toggle("plan", true);
  await toggle("goal", true);
  expect(host.querySelector("#icard-plan-tasks")?.textContent).toContain("Latest");
  expect(host.querySelector(".icard-text")?.textContent).toBe("Latest");
  update({ goal: {}, task_lists: { main: { items: [{ status: "pending" }] } } });
  expect(host.querySelector(".icard")).toBeNull();
});
