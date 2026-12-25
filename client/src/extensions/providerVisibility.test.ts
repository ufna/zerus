// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as preferences from "../store/settings";
import { providerPresentations } from "./providerPresentation";
import { launcherOf, launcherVisible, setLauncherVisible, type LauncherId } from "./providerVisibility";

const launchers: LauncherId[] = [...providerPresentations.map(entry => entry.id), "grok"];
const key = (id: string) => `client/launcher/${id}`;
beforeEach(async () => { await preferences.settingsReady; });
afterEach(async () => {
  vi.restoreAllMocks();
  preferences.restoreSettings();
  for (const id of launchers) if (!launcherVisible(id)) await setLauncherVisible(id, true);
  localStorage.removeItem(preferences.STORAGE_KEY);
});

it("recognizes exact launch commands and the dedicated Grok account without treating aliases as launchers", () => {
  for (const { id } of providerPresentations) {
    expect(launcherOf(id, "")).toBe(id);
    expect(launcherOf(id, "custom")).toBe(id);
  }
  expect(launcherOf("cursor", "native-grok")).toBe("grok");
  expect(launcherOf("cursor", "native-cursor")).toBe("cursor");
  expect(launcherOf("cursor", "native-grok-backup")).toBe("cursor");
  expect(launcherOf("codex", "native-grok")).toBe("codex");
  for (const id of ["grok", "deepseek", "sh", "shell", "bash", "Cursor", "dsh ", "unknown", "constructor"]) {
    expect(launcherOf(id, "native-grok")).toBeUndefined();
  }
});

it("matches native defaults and stores independent visibility choices for every launcher", async () => {
  expect(Object.keys(preferences.DEFAULTS).filter(k => k.startsWith("client/launcher/")).sort())
    .toEqual(launchers.map(key).sort());
  for (const id of launchers) {
    expect(preferences.DEFAULTS[key(id)]).toBe(true);
    expect(launcherVisible(id)).toBe(true);
    expect(await setLauncherVisible(id, false)).toBe(true);
    for (const other of launchers) expect(launcherVisible(other)).toBe(other !== id);
    const stored = await preferences.storageBackend(localStorage).load();
    expect(stored.values[key(id)]).toBe(false);
    expect(await setLauncherVisible(id, true)).toBe(true);
  }
});

it("accepts only typed known choices during browser migration and ignores malformed values", async () => {
  localStorage.setItem(preferences.STORAGE_KEY, JSON.stringify({
    [key("cursor")]: true, [key("grok")]: false, [key("codex")]: "false",
    [key("deepseek")]: false, [key("shell")]: false,
  }));
  expect(preferences.takeLegacy(localStorage, true).moves).toEqual({ [key("cursor")]: true, [key("grok")]: false });
  await preferences.setSetting(key("codex"), "false", { persist: false });
  expect(launcherVisible("codex")).toBe(true);
});

it("leaves launchers available and refuses writes while preferences are unavailable or input is invalid", async () => {
  await preferences.setSetting(key("grok"), false, { persist: false });
  expect(launcherVisible("grok")).toBe(false);
  const write = vi.spyOn(preferences, "setSetting");
  for (const unknown of ["deepseek", "bash", "sh", "__proto__", "../codex", "provider.cursor"]) {
    expect(await setLauncherVisible(unknown as LauncherId, false)).toBe(false);
  }
  // @ts-expect-error a stale or untyped caller cannot store a non-boolean
  expect(await setLauncherVisible("cursor", "false")).toBe(false);
  vi.spyOn(preferences, "settingsAvailable").mockReturnValue(false);
  expect(launcherVisible("grok")).toBe(true);
  expect(await setLauncherVisible("grok", true)).toBe(false);
  expect(write).not.toHaveBeenCalled();
});
