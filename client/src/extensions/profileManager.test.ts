// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { applyExtensionSettings, restoreSettings, setSetting, settings, settingsReady, STORAGE_KEY, text } from "../store/settings";
import { defaultLaunchers, launcherOrder, planOrder } from "./layouts";
import { captureProfile, type ExtensionProfile } from "./profiles";
import { exportProfileFile, removeProfile, reviewProfile, saveProfile, savedProfiles } from "./profileManager";

const library = "client/extensionProfiles";
const goal = "extensions/session.goal";
let original: ExtensionProfile;
beforeEach(async () => {
  await settingsReady;
  original = captureProfile("Original")!;
});
afterEach(async () => {
  vi.restoreAllMocks();
  restoreSettings();
  if (text(library)) await applyExtensionSettings({ [library]: text(library) }, { [library]: "" });
  const reset = reviewProfile(original);
  if (reset?.changes.length) expect(await reset.apply()).toBe(true);
});

it("previews only changed settings and applies a detached snapshot without touching identities or Activity", async () => {
  const focus = captureProfile("Focus")!;
  focus.extensions["analytics.tokens"] = false;
  focus.launchers.codex = false;
  focus.options.machineCards = 1;
  focus.planOrder = [...focus.planOrder].reverse();
  focus.launcherOrder = defaultLaunchers;
  focus.overview.hidden.sessions = true;
  focus.overview.wide.machines = false;
  focus.overview.order = [...focus.overview.order].reverse();
  const review = reviewProfile(focus)!;
  expect(review.changes).toHaveLength(8);
  expect(review.changes).toContainEqual({ label: "Codex", before: "Visible", after: "Hidden" });
  expect(review.changes.find(row => row.label === "Agent order in New session")?.before).toBe("Computer account order");
  expect(launcherOrder()).toBeUndefined();
  focus.launchers.codex = true;
  expect(await review.apply()).toBe(true);
  expect(settings["client/launcher/codex"]).toBe(false);
  expect(launcherOrder()).toEqual(defaultLaunchers);
  expect(planOrder()).toEqual(focus.planOrder);
  expect(review.stale()).toBe(true);
  expect(await review.apply()).toBe(false);
  expect(reviewProfile(review.profile)?.changes).toHaveLength(0);
  expect(Object.keys(JSON.parse(localStorage.getItem(STORAGE_KEY)!))).not.toContain("client/activitySnapshot");
  expect(savedProfiles()).toEqual([]);
});

it("binds saved reviews to the stored version, confirms exact removal and does not apply on save", async () => {
  const edited = captureProfile("Pinned")!;
  edited.extensions["session.goal"] = false;
  expect(await saveProfile(edited, true)).toBe(false);
  expect(await saveProfile(edited)).toBe(true);
  expect(await saveProfile(edited)).toBe(false);
  expect(savedProfiles()).toEqual([edited]);
  const review = reviewProfile(edited)!;
  expect(await removeProfile({ ...original, name: edited.name })).toBe(false);
  expect(await removeProfile(edited)).toBe(true);
  expect(await saveProfile({ ...original, name: edited.name })).toBe(true);
  expect(review.stale()).toBe(true);
  expect(await review.apply()).toBe(false);
  expect(settings[goal]).toBe(true);
  await expect(exportProfileFile(edited)).rejects.toThrow();
});

it("catches out-of-window changes even on unchanged keys and refuses a partial write", async () => {
  const p = captureProfile("Imported")!;
  p.launchers.grok = false;
  const review = reviewProfile(p)!;
  const raw = localStorage.getItem(STORAGE_KEY);
  const external = JSON.stringify({ ...JSON.parse(raw ?? "{}"), [goal]: false });
  try {
    localStorage.setItem(STORAGE_KEY, external);
    expect(await review.apply()).toBe(false);
    expect(await saveProfile(original, true)).toBe(false);
    expect(localStorage.getItem(STORAGE_KEY)).toBe(external);
    expect(settings["client/launcher/grok"]).toBe(true);
  } finally {
    if (raw === null) localStorage.removeItem(STORAGE_KEY);
    else localStorage.setItem(STORAGE_KEY, raw);
  }
});

it("keeps a damaged profile library untouched, never merges unrecognized fields", async () => {
  await setSetting(library, "not json", { persist: false });
  expect(savedProfiles()).toBeUndefined();
  expect(await saveProfile(original)).toBe(false);
  expect(await removeProfile(original)).toBe(false);
  expect(text(library)).toBe("not json");
  expect(reviewProfile(Object.assign({}, original, { accounts: [] }))).toBeUndefined();
});
