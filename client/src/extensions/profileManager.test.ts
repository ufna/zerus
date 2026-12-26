// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { applyExtensionSettings, restoreSettings, setSetting, settings, settingsReady, STORAGE_KEY, text } from "../store/settings";
import inspector from "./examples/inspector.json";
import { defaultLaunchers, launcherOrder, planOrder } from "./layouts";
import { setExtensionOption } from "./options";
import { packages, type InstalledPackage, type PackageManifest } from "./packages";
import { packageReference } from "./profilePackages";
import { captureProfile, encodeProfiles, MAX_PROFILES, profileValues, type ExtensionProfile } from "./profiles";
import * as registry from "./registry";
import { exportProfileFile, profileLibraries, removeProfile, reviewProfile, saveProfile, savedProfiles } from "./profileManager";

const library = "client/extensionProfiles";
const linked = "client/extensionProfilesWithPackages";
const goal = "extensions/session.goal";
const installed: InstalledPackage = {
  manifest: inspector as PackageManifest, digest: "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47",
  enabled: true, source: "local", previous: null,
};
const withPackage = (name = "Linked") => captureProfile(name, [packageReference(installed)])!;
let original: ExtensionProfile;
beforeEach(async () => {
  await settingsReady;
  original = captureProfile("Original")!;
});
afterEach(async () => {
  vi.restoreAllMocks();
  restoreSettings();
  for (const key of [library, linked]) {
    if (text(key)) expect(await applyExtensionSettings({ [key]: text(key) }, { [key]: "" })).toBe(true);
  }
  const reset = reviewProfile(original);
  if (reset?.changes.length) expect(await reset.apply()).toBe(true);
});

it.each([1, 2])("preserves unavailable built-in preferences while applying a schema %i profile", async schema => {
  const unavailable = "analytics.tokens";
  vi.spyOn(registry, "featureSupported").mockImplementation(id => id !== unavailable);
  const incoming = schema === 1 ? captureProfile("Imported")! : withPackage();
  const originalFlag = settings["extensions/analytics.tokens"];
  const originalOption = settings["client/extensionTokenShortcut"];
  expect(incoming.extensions[unavailable]).toBe(originalFlag);
  expect(incoming.options.tokenShortcut).toBe(originalOption);
  incoming.extensions[unavailable] = !originalFlag;
  incoming.options.tokenShortcut = !originalOption;
  expect(await setExtensionOption("tokenShortcut", !originalOption)).toBe(false);
  expect(profileValues(incoming)).not.toHaveProperty(["extensions/analytics.tokens"]);
  expect(profileValues(incoming)).not.toHaveProperty("client/extensionTokenShortcut");
  expect(reviewProfile(incoming)?.changes).toHaveLength(0);

  incoming.extensions["session.goal"] = !settings[goal];
  const review = reviewProfile(incoming)!;
  expect(review.changes).toHaveLength(1);
  expect(await review.apply()).toBe(true);
  expect(settings[goal]).toBe(incoming.extensions["session.goal"]);
  expect(settings["extensions/analytics.tokens"]).toBe(originalFlag);
  expect(settings["client/extensionTokenShortcut"]).toBe(originalOption);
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

it("shares the limit and trimmed names across libraries without rewriting the other format", async () => {
  const ordinary = Array.from({ length: MAX_PROFILES - 2 }, (_, i) => captureProfile("Local " + i)!);
  const padded = "  " + encodeProfiles(ordinary) + "\n";
  await setSetting(library, padded);
  expect(await saveProfile(withPackage("Local 0"))).toBe(false);
  expect(await saveProfile(withPackage())).toBe(true);
  expect(text(library)).toBe(padded);
  const saved = text(linked);
  expect(await saveProfile({ ...original, name: " Linked " })).toBe(false);
  expect(await saveProfile(original)).toBe(true);
  expect(text(linked)).toBe(saved);
  expect(savedProfiles()).toHaveLength(MAX_PROFILES);
  expect(await saveProfile(captureProfile("Another")!)).toBe(false);
  expect(await saveProfile(withPackage("Another"))).toBe(false);
  expect(savedProfiles()).toEqual([...ordinary, original, withPackage()]);
});

it("checks both libraries atomically when another window has claimed the selected name", async () => {
  const raw = localStorage.getItem(STORAGE_KEY);
  const external = JSON.stringify({ ...JSON.parse(raw ?? "{}"), [library]: encodeProfiles([original]) });
  try {
    localStorage.setItem(STORAGE_KEY, external);
    expect(await saveProfile(withPackage(original.name))).toBe(false);
    expect(localStorage.getItem(STORAGE_KEY)).toBe(external);
    expect(text(linked)).toBe("");
  } finally {
    if (raw === null) localStorage.removeItem(STORAGE_KEY);
    else localStorage.setItem(STORAGE_KEY, raw);
  }
});

it.each([library, linked])("preserves damaged %s while allowing access to the other library", async damaged => {
  const healthy = damaged === library ? withPackage() : original;
  expect(await saveProfile(healthy)).toBe(true);
  await setSetting(damaged, "truncated{");
  expect(profileLibraries()).toEqual({ damaged: true, entries: [healthy] });
  expect(savedProfiles()).toEqual([healthy]);
  expect(await saveProfile(withPackage("More"))).toBe(false);
  expect(await saveProfile(captureProfile("More")!)).toBe(false);
  expect(await removeProfile(healthy)).toBe(true);
  expect(savedProfiles()).toBeUndefined();
  expect(text(damaged)).toBe("truncated{");
  expect(JSON.parse(localStorage.getItem(STORAGE_KEY)!)[damaged]).toBe("truncated{");
});

it("captures only the selected, still-enabled exact copy and rechecks the live settings", async () => {
  const profile = withPackage();
  const snapshot = vi.spyOn(packages, "snapshot").mockReturnValue(undefined);
  const saving = vi.spyOn(packages, "saving").mockReturnValue(false);
  expect(await saveProfile(profile, true)).toBe(false);
  const { manifest } = installed;
  for (const patch of [
    { enabled: false }, { digest: "a".repeat(64) }, { manifest: { ...manifest, id: "another.id" } },
    { manifest: { ...manifest, version: "1.0.0" } }, { manifest: { ...manifest, permissions: [...manifest.permissions].reverse() } },
  ]) {
    snapshot.mockReturnValue({ revision: 1, packages: [{ ...installed, ...patch }] });
    expect(await saveProfile(profile, true)).toBe(false);
  }
  snapshot.mockReturnValue({ revision: 2, packages: [installed] });
  saving.mockReturnValue(true);
  expect(await saveProfile(profile, true)).toBe(false);
  saving.mockReturnValue(false);
  await setSetting(goal, false);
  expect(await saveProfile(profile, true)).toBe(false);
  expect(text(linked)).toBe("");
  const fresh = withPackage();
  expect(await saveProfile(fresh, true)).toBe(true);
  expect(savedProfiles()).toEqual([fresh]);
});

it("applies v2 preferences without installing packages and binds removal to the exact saved reference", async () => {
  const change = vi.spyOn(packages, "change");
  const snapshot = vi.spyOn(packages, "snapshot").mockReturnValue(undefined);
  const imported = withPackage();
  imported.extensions["session.goal"] = false;
  expect(await saveProfile(imported)).toBe(true);
  const review = reviewProfile(imported)!;
  expect(review.changes).toHaveLength(1);
  expect(settings[goal]).toBe(true);
  expect(await saveProfile(original)).toBe(true);
  const untouched = text(library);
  expect(review.stale()).toBe(false);
  expect(await review.apply()).toBe(true);
  expect(settings[goal]).toBe(false);
  expect(review.stale()).toBe(true);
  expect(await review.apply()).toBe(false);
  const pending = reviewProfile(imported)!;
  expect(pending.changes).toHaveLength(0);
  expect(await pending.apply()).toBe(false);
  expect(await removeProfile(imported)).toBe(true);
  expect(text(library)).toBe(untouched);
  expect(savedProfiles()).toEqual([original]);
  expect(settings[goal]).toBe(false);
  expect(snapshot).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});

it("rejects a stale v2 review and removal after replacement with the same name and different digest", async () => {
  const profile = withPackage();
  profile.extensions["session.goal"] = false;
  expect(await saveProfile(profile)).toBe(true);
  const review = reviewProfile(profile)!;
  const replacement = { ...profile, schema: 2 as const, packages: [{ ...packageReference(installed), digest: "b".repeat(64) }] };
  await setSetting(linked, encodeProfiles([replacement], 2)!);
  expect(review.stale()).toBe(true);
  expect(await review.apply()).toBe(false);
  expect(settings[goal]).toBe(true);
  expect(await removeProfile(profile)).toBe(false);
  expect(savedProfiles()).toEqual([replacement]);
  await expect(exportProfileFile(profile)).rejects.toThrow();
  expect(await removeProfile(replacement)).toBe(true);
});
