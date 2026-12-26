import { afterEach, expect, expectTypeOf, it, vi } from "vitest";
import {
  acceptsRegistration, extensionIds, extensions, featureContract, featureSupported, type ExtensionFor,
} from "./registry";

const preferences = vi.hoisted(() => ({
  flag: vi.fn(() => true), setSetting: vi.fn(async () => true),
  settingsAvailable: vi.fn(() => true), settingsLoaded: vi.fn(() => true),
}));
vi.mock("../store/settings", () => preferences);

afterEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("admits every shipped registration without reading preferences or importing its implementation", () => {
  expectTypeOf<ExtensionFor<"activity.reply">>().toEqualTypeOf<"activity.reply-media">();
  expectTypeOf<ExtensionFor<"session.inspector">>().toEqualTypeOf<
    "session.goal" | "session.plan" | "session.claude-loops" | "session.usage-breakdown"
  >();
  expect(extensionIds).toHaveLength(18);
  const slots = new Set<string>();
  for (const id of extensionIds) {
    const contract = featureContract(id);
    expect(contract.slot).toBe("builtin." + extensions[id].slot);
    expect(contract.required).toEqual(extensions[id].required);
    expect(featureSupported(id), id).toBe(true);
    slots.add(contract.slot);
  }
  expect(slots.size).toBe(11);
  // Public session.inspector/1 has a separate version history.
  expect(featureContract("session.goal")).toEqual({
    slot: "builtin.session.inspector", required: { major: 1, minor: 0 }, available: { major: 1, minor: 0 },
  });
  for (const method of Object.values(preferences)) expect(method).not.toHaveBeenCalled();
});

it("rejects unknown slots, public package identifiers and incompatible version requests", () => {
  const spec = extensions["session.goal"];
  expect(acceptsRegistration(spec)).toBe(true);
  for (const slot of ["unknown", "toString", "__proto__", "session.inspector/1", "builtin.session.inspector"]) {
    expect(acceptsRegistration({ ...spec, slot }), slot).toBe(false);
  }
  for (const required of [
    { major: 2, minor: 0 }, { major: 1, minor: 1 }, { major: 1, minor: -1 }, { major: 1, minor: 0.1 },
  ]) expect(acceptsRegistration({ ...spec, required })).toBe(false);
});

it("isolates an incompatible registration from both reads and writes and never rechecks on hot paths", async () => {
  vi.resetModules();
  const versions = await import("./apiVersions");
  const check = vi.spyOn(versions, "supportsVersion").mockReturnValueOnce(false);
  const registry = await import("./registry");
  const [rejected, accepted] = registry.extensionIds;
  expect(check).toHaveBeenCalledTimes(registry.extensionIds.length);
  expect(registry.featureSupported(rejected)).toBe(false);
  expect(registry.extensionEnabled(rejected)).toBe(false);
  expect(await registry.setExtensionEnabled(rejected, true)).toBe(false);
  expect(await registry.setExtensionEnabled(rejected, false)).toBe(false);
  expect(preferences.settingsAvailable).not.toHaveBeenCalled();
  expect(preferences.flag).not.toHaveBeenCalled();
  expect(preferences.setSetting).not.toHaveBeenCalled();

  for (let i = 0; i < 100; i++) expect(registry.extensionEnabled(accepted)).toBe(true);
  expect(preferences.flag).toHaveBeenCalledWith("extensions/" + accepted);
  expect(await registry.setExtensionEnabled(accepted, false)).toBe(true);
  expect(preferences.setSetting).toHaveBeenCalledWith("extensions/" + accepted, false);
  expect(check).toHaveBeenCalledTimes(registry.extensionIds.length);
});
