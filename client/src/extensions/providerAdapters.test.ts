import { expect, it } from "vitest";
import { supportsVersion } from "./apiVersions";
import inventory from "./provider-adapters.json";
import { capabilities, providerAdapters, providerContracts } from "./providerAdapters";

const v10 = { major: 1, minor: 0 };
const v11 = { major: 1, minor: 1 };
const v12 = { major: 1, minor: 2 };
const v13 = { major: 1, minor: 3 };
const requires = (agent: string) => inventory.adapters.find(row => row.id === `provider.${agent}`)!.requires;

it("keeps all ten native adapters in launcher order with their admitted capabilities", () => {
  expect(Object.keys(inventory.available).sort()).toEqual(Object.keys(capabilities).sort());
  expect(providerAdapters.map(entry => [entry.agent, entry.capabilities])).toEqual([
    ["codex", ["catalog", "defaults", "launch", "history"]],
    ["claude", ["catalog", "defaults", "launch", "history"]],
    ["kimi", ["catalog", "defaults", "history"]],
    ["qwen", ["history"]],
    ["hermes", ["history"]],
    ["cursor", ["acp"]],
    ["agy", ["catalog", "defaults", "launch", "history"]],
    ["dsh", ["binding"]],
    ["opencode", ["catalog", "binding"]],
    ["grok", ["acp"]],
  ]);
  for (const entry of providerAdapters) {
    expect(entry.launcher).toBe(entry.agent);
    expect(entry.accountProvider).toBe(entry.agent === "grok" ? "cursor" : entry.agent);
    expect(entry.contracts.map(row => row.slot)).toEqual(entry.capabilities.map(key => `provider.${key}`));
    for (const { available, required } of entry.contracts) expect(supportsVersion(available, required)).toBe(true);
  }
});

it.each([
  ["catalog", "codex", "claude"],
  ["acp", "cursor", "grok"],
] as const)("checks the %s minor per registration and preserves mismatches for diagnostics", (key, basic, extended) => {
  const slot = `provider.${key}`;
  expect(providerContracts(requires(basic)).contracts).toContainEqual({
    slot, required: v10, available: key === "catalog" ? v13 : v11,
  });
  const older = { ...inventory.available, [key]: v10 };
  expect(providerContracts(requires(basic), older).capabilities).toContain(key);
  const mismatch = providerContracts(requires(extended), older);
  expect(mismatch.contracts).toContainEqual({ slot, required: v11, available: v10 });
  expect(mismatch.capabilities).toEqual(key === "catalog" ? ["defaults", "launch", "history"] : []);
});

it("requires the machine catalog contract only for Antigravity", () => {
  const previous = { ...inventory.available, catalog: v11 };
  for (const agent of ["claude", "codex", "kimi"]) {
    expect(providerContracts(requires(agent), previous).capabilities).toContain("catalog");
  }
  const agy = providerContracts(requires("agy"), previous);
  expect(agy.capabilities).toEqual(["defaults", "launch", "history"]);
  expect(agy.contracts).toContainEqual({ slot: "provider.catalog", required: v12, available: v11 });
});

it("requires the service catalog contract for OpenCode without changing session binding", () => {
  const previous = { ...inventory.available, catalog: v12 };
  expect(providerContracts(requires("agy"), previous).capabilities).toContain("catalog");
  const opencode = providerContracts(requires("opencode"), previous);
  expect(opencode.capabilities).toEqual(["binding"]);
  expect(opencode.contracts).toContainEqual({ slot: "provider.catalog", required: v13, available: v12 });
});

it("keeps independent slots usable when one host major changes or a registration is missing", () => {
  const other = { major: 2, minor: 100 };
  expect(providerContracts(requires("claude"), { launch: other, defaults: v11 })).toEqual({
    capabilities: ["defaults"],
    contracts: [
      { slot: "provider.defaults", required: v10, available: v11 },
      { slot: "provider.launch", required: v10, available: other },
    ],
  });
});

it("never advertises malformed, unknown or inherited slots", () => {
  const invalid = { catalog: { major: 0, minor: 1 }, history: { major: 1, minor: 65536 }, unknown: v10 };
  const empty = { contracts: [], capabilities: [] };
  expect(providerContracts(invalid)).toEqual(empty);
  expect(providerContracts(requires("codex"), invalid)).toEqual(empty);
  expect(providerContracts(Object.create(requires("claude")))).toEqual(empty);
  expect(providerContracts(requires("codex"), Object.create(inventory.available))).toEqual(empty);
});
