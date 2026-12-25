// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import focus from "./examples/profiles/focus.json";
import * as preferences from "../store/settings";
import { builtinPlan, defaultLaunchers, defaultPlan } from "./layouts";
import {
  captureProfile, encodeProfiles, MAX_PROFILE_BYTES, MAX_PROFILE_NAME_LENGTH, MAX_PROFILES,
  parseProfile, profileValues, readProfiles, validProfileName,
} from "./profiles";

const current = (name = "Focus") => captureProfile(name)!;
const stored = (order: readonly string[]) => JSON.stringify({ version: 1, order });
const apply = (values: preferences.Settings) => Promise.all(Object.entries(values)
  .map(([key, value]) => preferences.setSetting(key, value, { persist: false })));
const envelope = (profiles: unknown) => JSON.stringify({ schema: 1, profiles });
const bytes = (value: string) => new TextEncoder().encode(value).length;

beforeEach(async () => { await preferences.settingsReady; });
afterEach(() => {
  vi.restoreAllMocks();
  preferences.restoreSettings();
});

it("round-trips only the 35 host preferences, preserving hidden cards, width and custom order", async () => {
  const overview = {
    order: ["limits", "sessions", "machines", "metrics"],
    wide: { metrics: false, machines: false, sessions: true, limits: true },
    hidden: { metrics: true, sessions: true },
  };
  const changed = {
    "extensions/session.plan": false, "extensions/overview.machines": false,
    "client/launcher/dsh": false, "client/launcher/grok": false,
    "client/extensionMachineCards": 1, "client/extensionLimitPreview": 4,
    "client/extensionTokenShortcut": false, "client/extensionPackageNotices": false,
    "client/launcherOrder": stored([...defaultLaunchers].reverse()),
    "client/planOrder": stored([...defaultPlan].reverse()),
    "client/overviewLayout": JSON.stringify({ version: 1, ...overview }),
  };
  await apply({ ...changed, "workspace/theme": "private-theme", "client/extensionProfiles": "private-list" });
  const profile = current("  Рабочий  ");
  expect(profile.name).toBe("Рабочий");
  expect(profile.overview).toEqual(overview);
  expect(Object.keys(profile.extensions)).toHaveLength(18);
  expect(Object.keys(profile.launchers)).toHaveLength(10);
  expect(Object.keys(profile.options)).toHaveLength(4);
  const exported = JSON.stringify(profile, null, 2);
  expect(exported).not.toMatch(/private-|extensions\/|client\/|workspace\//);
  expect(parseProfile(exported)).toEqual(profile);
  const values = profileValues(profile);
  expect(Object.keys(values)).toHaveLength(35);
  expect(values).toMatchObject(changed);
  expect(Object.keys(values).every(key => Object.hasOwn(preferences.DEFAULTS, key))).toBe(true);
  preferences.restoreSettings();
  await apply(values);
  expect(current(profile.name)).toEqual(profile);
});

it("captures effective local values only when readable and keeps native and explicit grouping distinct", async () => {
  const native = current();
  expect(native.launcherOrder).toBeNull();
  expect(profileValues(native)["client/launcherOrder"]).toBe("");
  await apply({
    "client/launcherOrder": stored(defaultLaunchers), "client/planOrder": stored([...builtinPlan].reverse()),
    "client/overviewLayout": "{", "client/extensionMachineCards": -1,
  });
  const profile = current();
  expect(profile.launcherOrder).toEqual(defaultLaunchers);
  expect(profileValues(profile)["client/launcherOrder"]).toBe(stored(defaultLaunchers));
  const legacy = [...builtinPlan].reverse();
  expect(profile.planOrder).toEqual([...legacy, ...defaultPlan.slice(legacy.length)]);
  expect(profile.overview).toEqual(native.overview);
  expect(profile.options).toEqual(native.options);
  vi.spyOn(preferences, "settingsAvailable").mockReturnValue(false);
  expect(captureProfile("Focus")).toBeUndefined();
  expect(parseProfile(JSON.stringify(profile))).toEqual(profile);
});

it("trims display names, counts Unicode characters and rejects unsafe text before trimming", () => {
  const name = "📝".repeat(MAX_PROFILE_NAME_LENGTH);
  expect(current(" " + name + " ").name).toBe(name);
  for (const bad of ["", "  ", name + "x", "\u200b", "\nName", "Name\t", "a\u0000", "b\u0085",
    "a\u202eb", "\u2066c", "a\u200f", "\u061c", "\u2028", "\u2029", "a\ud800b"]) {
    expect(validProfileName(bad)).toBe(false);
    expect(captureProfile(bad)).toBeUndefined();
    expect(parseProfile(JSON.stringify({ ...current(), name: bad }))).toBeUndefined();
  }
});

it("fails closed on unknown or missing fields, wrong types, forged IDs and partial layouts", () => {
  const p = current();
  const { extensions, launchers, options, overview } = p;
  const { order, hidden, wide } = overview;
  for (const key of Object.keys(p)) expect(parseProfile(JSON.stringify({ ...p, [key]: undefined }))).toBeUndefined();
  for (const patch of [
    { schema: "1" }, { schema: 2 }, { name: 7 }, { packages: [] }, { "workspace/theme": "dark" },
    { extensions: { ...extensions, "session.goal": "true" } },
    { extensions: { ...extensions, "session.goal": undefined, "studio.unknown": false } },
    { launchers: { ...launchers, grok: undefined } }, { launchers: { ...launchers, dsh: undefined, deepseek: true } },
    { launchers: [] }, { options: { ...options, machineCards: 4 } }, { options: { ...options, limitPreview: "8" } },
    { options: { ...options, packageNotices: 0 } }, { options: { ...options, tokenShortcut: undefined } },
    { options: { ...options, secret: false } }, { launcherOrder: [] }, { launcherOrder: "native" },
    { launcherOrder: ["deepseek", ...defaultLaunchers.slice(1)] }, { launcherOrder: ["grok", ...defaultLaunchers.slice(1)] },
    { planOrder: builtinPlan }, { planOrder: ["studio.activity", ...defaultPlan.slice(1)] },
    { planOrder: ["main", ...defaultPlan.slice(1)] }, { overview: { ...overview, version: 1 } },
    { overview: { ...overview, order: [order[1], ...order.slice(1)] } },
    { overview: { ...overview, order: ["studio.metric", ...order.slice(1)] } },
    { overview: { ...overview, hidden: { ...hidden, machines: false } } },
    { overview: { ...overview, wide: { ...wide, sessions: undefined } } },
    { overview: { ...overview, wide: { ...wide, limits: 1 } } },
  ]) {
    const malformed = JSON.stringify({ ...p, ...patch });
    expect(parseProfile(malformed), JSON.stringify(patch)).toBeUndefined();
  }
  for (const bad of ["", "{", "null", "[]", "false", envelope([p])]) expect(parseProfile(bad)).toBeUndefined();
});

it("distinguishes escaped duplicate JSON keys from punctuation in a name and canonicalizes key order", () => {
  const p = current('{"name": "\\", "schema": 2}');
  const value = JSON.stringify(p);
  expect(parseProfile(value)).toEqual(p);
  const shuffled = Object.fromEntries(Object.entries(p.extensions).reverse());
  expect(JSON.stringify(parseProfile(JSON.stringify({ ...p, extensions: shuffled })))).toBe(value);
  for (const bad of [
    '{"schema":2,' + value.slice(1), '{"\\u006eame":"spoof",' + value.slice(1),
    '{"__proto__":{},' + value.slice(1),
    value.replace('"machineCards":', '"machine\\u0043ards"  : 1, "machineCards":'),
    value.replace('"wide":{', '"wide":{"limits":false,'),
  ]) {
    expect(parseProfile(bad)).toBeUndefined();
    expect(readProfiles('{"schema":1,"profiles":[' + bad + ']}')).toBeUndefined();
  }
});

it("bounds both imports and saved entries by UTF-8 bytes, including whitespace", () => {
  const value = JSON.stringify(current("Код"));
  const atLimit = "{".padEnd(1 + MAX_PROFILE_BYTES - bytes(value)) + value.slice(1);
  const over = "{ " + atLimit.slice(1);
  expect(over.length).toBeLessThan(MAX_PROFILE_BYTES);
  expect(parseProfile(atLimit)).toEqual(current("Код"));
  expect(parseProfile(over)).toBeUndefined();
  const wrap = (s: string) => '{"schema":1,"profiles":[' + s + ']}';
  expect(readProfiles(wrap(over))).toBeUndefined();
  const list = wrap(atLimit);
  const full = list + " ".repeat(128 * 1024 - bytes(list));
  expect(readProfiles(full)).toEqual([current("Код")]);
  expect(readProfiles(full + " ")).toBeUndefined();
});

it("validates the full saved list in both directions, with case-sensitive unique names", () => {
  expect(readProfiles("")).toEqual([]);
  expect(readProfiles(encodeProfiles([])!)).toEqual([]);
  const profiles = Array.from({ length: MAX_PROFILES }, (_, i) => current("Profile " + i));
  expect(readProfiles(encodeProfiles(profiles)!)).toEqual(profiles);
  const p = current();
  expect(readProfiles(encodeProfiles([p, current("focus")])!)).toEqual([p, current("focus")]);
  for (const bad of [
    [...profiles, p], [p, { ...p, name: " Focus  " }], [p, { ...current("Other"), extra: 0 }],
    [p, { ...current("Other"), planOrder: ["main"] as const }],
  ]) {
    expect(encodeProfiles(bad)).toBeUndefined();
    expect(readProfiles(envelope(bad))).toBeUndefined();
  }
  for (const bad of [" ", "[]", "null", envelope({}), envelope([null]), envelope([p, null]),
    '{"schema":1,"profiles":[],"profiles":[]}', '{"schema":1,"profiles":[],"extra":false}', '{"schema":2,"profiles":[]}']) {
    expect(readProfiles(bad)).toBeUndefined();
  }
});

// A new built-in or card needs an explicit compatibility decision before it
// can change the inventory accepted by existing v1 libraries.
it("opens the published v1 profile both alone and inside a saved library", () => {
  expect(parseProfile(JSON.stringify(focus))).toEqual(focus);
  expect(readProfiles(envelope([focus]))).toEqual([focus]);
});
