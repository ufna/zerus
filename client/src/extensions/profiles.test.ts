// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import focus from "./examples/profiles/focus.json";
import * as preferences from "../store/settings";
import { builtinPlan, defaultLaunchers, defaultPlan } from "./layouts";
import { MAX_PROFILE_PACKAGES, PROFILE_PACKAGE_PERMISSIONS } from "./profilePackages";
import {
  captureProfile, encodeProfiles, MAX_PACKAGE_PROFILE_BYTES, MAX_PROFILE_BYTES, MAX_PROFILE_NAME_LENGTH, MAX_PROFILES,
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
  expect(Object.keys(values)).not.toContain("extensions/messaging.telegram");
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
    { planOrder: [defaultPlan[1], ...defaultPlan.slice(1)] }, { overview: { ...overview, version: 1 } },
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

const reference = {
  id: "studio.inspector", version: "0.1.0", digest: "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47",
  permissions: ["session.progress.render/1", "session.subagents.render/1"],
};

it("captures detached v2 references without affecting the 35 settings or the v1 wire format", () => {
  const ordinary = current();
  expect(captureProfile("Focus", [])).toEqual(ordinary);
  const input = [{ ...reference, permissions: [...reference.permissions] }];
  const profile = captureProfile(" Focus ", input)!;
  input[0].permissions.reverse();
  input[0].id = "changed.id";
  input.pop();
  expect(profile).toEqual({ ...ordinary, schema: 2, packages: [reference] });
  expect(profileValues(profile)).toEqual(profileValues(ordinary));
  expect(parseProfile(JSON.stringify(profile))).toEqual(profile);
  const { schema, ...v1 } = focus;
  expect(schema).toBe(1);
  expect(JSON.stringify(parseProfile(JSON.stringify(focus)))).toBe(JSON.stringify(focus));
  expect(parseProfile(JSON.stringify({ schema: 2, ...v1, packages: [reference] })))
    .toEqual({ schema: 2, ...v1, packages: [reference] });
});

it("keeps libraries separate, rejecting mixed entries, bad references and duplicate escaped fields", () => {
  const p1 = current(), p2 = captureProfile("Focus", [reference])!;
  const library = encodeProfiles([p2], 2)!;
  expect(readProfiles("", 2)).toEqual([]);
  expect(readProfiles(library, 2)).toEqual([p2]);
  expect(readProfiles(library)).toBeUndefined();
  expect(readProfiles(envelope([p1]), 2)).toBeUndefined();
  expect(readProfiles(envelope([p2]))).toBeUndefined();
  expect(readProfiles(JSON.stringify({ schema: 2, profiles: [p1] }), 2)).toBeUndefined();
  expect(encodeProfiles([p1], 2)).toBeUndefined();
  expect(encodeProfiles([p2])).toBeUndefined();
  expect(encodeProfiles([p2, { ...p2, name: " Focus" }], 2)).toBeUndefined();
  const extra = { ...reference, manifest: {}, enabled: true };
  expect(captureProfile("Focus", [extra])).toBeUndefined();
  expect(captureProfile("Focus", [reference, { ...reference, version: "0.2.0" }])).toBeUndefined();
  for (const packages of [undefined, [], null, [null], [reference, reference], [extra], [{ ...reference, permissions: [] }]]) {
    const bad = { ...p2, packages };
    expect(parseProfile(JSON.stringify(bad))).toBeUndefined();
    expect(readProfiles(JSON.stringify({ schema: 2, profiles: [bad] }), 2)).toBeUndefined();
  }
  expect(parseProfile(JSON.stringify({ ...p1, packages: [reference] }))).toBeUndefined();
  expect(parseProfile(JSON.stringify({ ...p2, schema: 3 }))).toBeUndefined();
  expect(parseProfile(JSON.stringify({ ...p2, options: {} }))).toBeUndefined();
  expect(parseProfile(JSON.stringify(p2).replace('"digest":', '"\\u0064igest":"fake","digest":'))).toBeUndefined();
  expect(readProfiles(library.replace('"id":', '"id":"fake.id","id":'), 2)).toBeUndefined();
});

it("applies the 16 KiB UTF-8 limit to standalone and embedded v2 entries", () => {
  const p = captureProfile("Пакеты", [reference])!;
  const value = JSON.stringify(p);
  const atLimit = "{".padEnd(1 + MAX_PACKAGE_PROFILE_BYTES - bytes(value)) + value.slice(1);
  const over = "{ " + atLimit.slice(1);
  const wrap = (s: string) => '{"schema":2,"profiles":[' + s + ']}';
  expect(bytes(atLimit)).toBe(16384);
  expect(parseProfile(atLimit)).toEqual(p);
  expect(parseProfile(over)).toBeUndefined();
  expect(readProfiles(wrap(atLimit), 2)).toEqual([p]);
  expect(readProfiles(wrap(over), 2)).toBeUndefined();
});

it("fits twelve profiles with sixteen maximum-length package references, including pretty export", () => {
  const permissions = [...PROFILE_PACKAGE_PERMISSIONS].sort((a, b) => b.length - a.length).slice(0, 4);
  const packages = Array.from({ length: 16 }, (_, i) => ({
    id: ("m".repeat(40) + ".").repeat(2) + ("p" + i).padEnd(14, "x"),
    version: "4294967295.4294967295.4294967295", digest: "a".repeat(64), permissions,
  }));
  expect(packages).toHaveLength(MAX_PROFILE_PACKAGES);
  expect(packages[0].id).toHaveLength(96);
  expect(captureProfile("Too many", [...packages, reference])).toBeUndefined();
  const captured = captureProfile("Full", packages)!;
  const full = { ...captured, launcherOrder: defaultLaunchers, options: {
    machineCards: 3, limitPreview: 12, tokenShortcut: false, packageNotices: false,
  } };
  const largest = parseProfile(JSON.stringify(full, (_, v) => typeof v === "boolean" ? false : v))!;
  const profiles = Array.from({ length: 12 }, (_, i) => ({ ...largest, name: String.fromCodePoint(0x1f600 + i).repeat(64) }));
  for (const profile of profiles) {
    const pretty = JSON.stringify(profile, null, 2) + "\n";
    expect(bytes(pretty)).toBeLessThanOrEqual(MAX_PACKAGE_PROFILE_BYTES);
    expect(parseProfile(pretty)).toEqual(profile);
  }
  const library = encodeProfiles(profiles, 2)!;
  expect(bytes(library)).toBeLessThanOrEqual(128 * 1024);
  expect(readProfiles(library, 2)).toEqual(profiles);
  expect(readProfiles(library + " ".repeat(128 * 1024 - bytes(library) + 1), 2)).toBeUndefined();
  expect(encodeProfiles([...profiles, captured], 2)).toBeUndefined();
});
