// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as preferences from "../store/settings";
import { providerPresentations } from "./providerPresentation";
import {
  builtinPlan, defaultLaunchers, defaultPlan, launcherOrder, planOrder, saveLauncherOrder, savePlanOrder, type PlanPart,
} from "./layouts";

const launchKey = "client/launcherOrder", planKey = "client/planOrder";
const stored = (order: unknown) => JSON.stringify({ version: 1, order });
const tryValue = (key: string, value: string) => preferences.setSetting(key, value, { persist: false });

beforeEach(async () => { await preferences.settingsReady; });
afterEach(async () => {
  vi.restoreAllMocks();
  preferences.restoreSettings();
  await Promise.all([saveLauncherOrder(undefined), savePlanOrder(undefined)]);
  localStorage.removeItem(preferences.STORAGE_KEY);
});

it("preserves native ordering until explicitly grouped, including when grouping by the suggested list", async () => {
  expect(defaultLaunchers).toEqual([...providerPresentations.map(entry => entry.id), "grok"]);
  expect(builtinPlan).toEqual(["loops", "main", "goal", "plan", "agents"]);
  expect(defaultPlan).toEqual([...builtinPlan, "package-progress", "package-subagents", "package-activity", "package-groups"]);
  expect(Object.isFrozen(defaultLaunchers)).toBe(true);
  expect(Object.isFrozen(defaultPlan)).toBe(true);
  expect(launcherOrder()).toBeUndefined();
  expect(planOrder()).toBe(defaultPlan);
  expect(await saveLauncherOrder(defaultLaunchers)).toBe(true);
  expect(launcherOrder()).toEqual(defaultLaunchers);
  expect(await saveLauncherOrder(undefined)).toBe(true);
  expect(launcherOrder()).toBeUndefined();
  expect(preferences.text(launchKey)).toBe("");
});

it("extends exact five-, seven- and eight-card permutations without rewriting the saved preference", async () => {
  const legacy = [...builtinPlan].reverse();
  const seven: PlanPart[] = ["package-subagents", ...legacy, "package-progress"];
  const eight: PlanPart[] = ["package-activity", ...seven];
  for (const [order, added] of [
    [legacy, ["package-progress", "package-subagents", "package-activity", "package-groups"]],
    [seven, ["package-activity", "package-groups"]],
    [eight, ["package-groups"]],
  ] as const) {
    await tryValue(planKey, stored(order));
    expect(planOrder()).toEqual([...order, ...added]);
    expect(Object.isFrozen(planOrder())).toBe(true);
    expect(preferences.text(planKey)).toBe(stored(order));
    expect(await savePlanOrder(order)).toBe(false);
  }
  for (const bad of [
    [...legacy.slice(1), "package-progress"], [...legacy, "package-subagents"], [legacy[1], ...legacy.slice(1)],
    [...legacy, "package-progress", "package-activity"], [...legacy, "package-subagents", "package-subagents"],
    ["studio.activity", ...seven.slice(1)], ["package-activity", ...seven.slice(1)],
    ["package-groups", ...seven], ["package-progress", ...seven], ["studio.groups", ...seven],
  ]) {
    await tryValue(planKey, stored(bad));
    expect(planOrder()).toBe(defaultPlan);
  }
});

it("persists immutable, independent snapshots and resets order without altering visibility", async () => {
  const launch = [...defaultLaunchers].reverse(), plan = [...defaultPlan].reverse();
  await preferences.setSetting("extensions/session.goal", false, { persist: false });
  await preferences.setSetting("client/launcher/grok", false, { persist: false });
  const writes = Promise.all([saveLauncherOrder(launch), savePlanOrder(plan)]);
  launch.pop();
  plan.pop();
  expect(await writes).toEqual([true, true]);
  const savedLaunch = launcherOrder(), savedPlan = planOrder();
  expect(savedLaunch).toEqual([...defaultLaunchers].reverse());
  expect(savedPlan).toEqual([...defaultPlan].reverse());
  expect(Object.isFrozen(savedLaunch)).toBe(true);
  expect(Object.isFrozen(savedPlan)).toBe(true);
  expect(launcherOrder()).toBe(savedLaunch);
  expect(planOrder()).toBe(savedPlan);
  const storedPrefs = await preferences.storageBackend(localStorage).load();
  expect(storedPrefs.values[launchKey]).toBe(stored(savedLaunch));
  expect(storedPrefs.values[planKey]).toBe(stored(savedPlan));
  expect(await savePlanOrder(undefined)).toBe(true);
  expect(planOrder()).toBe(defaultPlan);
  expect(launcherOrder()).toBe(savedLaunch);
  expect(preferences.flag("extensions/session.goal")).toBe(false);
  expect(preferences.flag("client/launcher/grok")).toBe(false);
});

it("falls back on malformed, oversized, partial, duplicated, foreign or future orders", async () => {
  for (const [key, ids] of [[launchKey, defaultLaunchers], [planKey, defaultPlan]] as const) {
    const reversed = [...ids].reverse();
    const valid = stored(reversed);
    const fallback = () => {
      expect(launcherOrder()).toBeUndefined();
      expect(planOrder()).toBe(defaultPlan);
    };
    for (const bad of [
      "{", "null", JSON.stringify(reversed), JSON.stringify({ version: 2, order: reversed }),
      JSON.stringify({ version: 1, order: reversed, hidden: ["goal"] }),
      stored(reversed.slice(0, -1)), stored([...reversed, reversed[0]]),
      stored([reversed[1], ...reversed.slice(1)]), stored(["local.package", ...reversed.slice(1)]),
      stored([null, ...reversed.slice(1)]), valid.padEnd(513),
    ]) {
      await tryValue(key, bad);
      fallback();
    }
    await tryValue(key, valid.padEnd(512));
    expect(key === launchKey ? launcherOrder() : planOrder()).toEqual(reversed);
    await tryValue(key, "");
  }
});

it("rejects invalid writes and reports unavailable or failed saves without replacing prior orders", async () => {
  const plan = [...defaultPlan].reverse(), launch = [...defaultLaunchers].reverse();
  await tryValue(planKey, stored(plan));
  await tryValue(launchKey, stored(launch));
  const write = vi.spyOn(preferences, "setSetting");
  expect(await savePlanOrder(["main", "main", "goal", "plan", "agents"])).toBe(false);
  expect(await saveLauncherOrder(launch.slice(1))).toBe(false);
  expect(await savePlanOrder(["package" as PlanPart, ...plan.slice(1)])).toBe(false);
  // @ts-expect-error a plan sequence cannot be used as a launcher order
  expect(await saveLauncherOrder(defaultPlan)).toBe(false);
  const available = vi.spyOn(preferences, "settingsAvailable").mockReturnValue(false);
  expect(launcherOrder()).toBeUndefined();
  expect(planOrder()).toBe(defaultPlan);
  expect(await savePlanOrder(undefined)).toBe(false);
  expect(await saveLauncherOrder(defaultLaunchers)).toBe(false);
  expect(write).not.toHaveBeenCalled();
  available.mockRestore();
  write.mockResolvedValueOnce(false).mockRejectedValueOnce(new Error("offline"));
  expect(await saveLauncherOrder(undefined)).toBe(false);
  expect(await savePlanOrder(defaultPlan)).toBe(false);
  expect(launcherOrder()).toEqual(launch);
  expect(planOrder()).toEqual(plan);
});
