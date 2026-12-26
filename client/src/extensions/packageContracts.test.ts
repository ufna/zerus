// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import outcomes from "../../../crates/extension-contract/examples/tool-outcomes.json";
import sample from "./examples/inspector.json";
import activity from "./examples/activity.json";
import grouped from "./examples/activity-groups.json";
import type { PackageManifest } from "./packages";
import { readPackageContracts, requiredMinor, type SlotContract } from "./packageContracts";

const overview: SlotContract = {
  slot: "overview.metric/1", minor: 0, queries: [
    { query: "overview.all/1", since: 0, permission: "overview.all.read/1" },
  ],
};
const views: SlotContract = {
  slot: "sessions.view/1", minor: 0, queries: [
    { query: "sessions.background/1", since: 0, permission: "sessions.view.render/1" },
  ],
};
const inspector: SlotContract = {
  slot: "session.inspector/1", minor: 2, queries: [
    { query: "session.progress/1", since: 0, permission: "session.progress.render/1" },
    { query: "session.subagents/1", since: 0, permission: "session.subagents.render/1" },
    { query: "activity.breakdown/1", since: 1, permission: "activity.breakdown.render/1" },
    { query: "activity.groups/1", since: 2, permission: "activity.groups.render/1" },
  ],
};
const contracts = [overview, views, inspector];
function setup() {
  const invoke = vi.fn().mockResolvedValue(contracts);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  return invoke;
}
afterEach(() => { vi.unstubAllGlobals(); });

it("reads the host contracts only on demand without imposing the current host's minor versions", async () => {
  const invoke = setup();
  expect(invoke).not.toHaveBeenCalled();
  expect(await readPackageContracts()).toStrictEqual(contracts);
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0][0]).toBe("extension_package_contracts");
  expect(invoke.mock.calls[0][1] ?? {}).toEqual({});
  const future = { ...overview, minor: 65535, queries: [{ ...overview.queries[0], since: 65535 }] };
  invoke.mockResolvedValueOnce([future, views, inspector]);
  expect((await readPackageContracts())[0]).toEqual(future);
});

it("uses the highest contributed query minimum and explicit floor independently per slot", () => {
  expect(requiredMinor(sample as PackageManifest, inspector)).toBe(0);
  expect(requiredMinor(activity as PackageManifest, inspector)).toBe(1);
  expect(requiredMinor(grouped as PackageManifest, inspector)).toBe(2);
  const rate = outcomes as PackageManifest;
  expect(requiredMinor(rate, inspector)).toBe(3);
  expect(requiredMinor(rate, overview)).toBe(0);
  expect(requiredMinor({ ...rate, requires: {
    ...rate.requires, minimum: [{ slot: inspector.slot, minor: 5 }],
  } }, inspector)).toBe(5);
  const mixed: PackageManifest = {
    ...(grouped as PackageManifest),
    contributes: [
      ...(grouped as PackageManifest).contributes, ...(activity as PackageManifest).contributes,
      { id: "count", slot: "overview.metric/1", query: "overview.all/1", scope: "selection" },
    ],
    requires: {
      extensions: 1, features: ["session.inspector/1", "overview.metric/1",
        "activity.groups/1", "activity.breakdown/1", "overview.all/1"],
      minimum: [{ slot: inspector.slot, minor: 1 }, { slot: overview.slot, minor: 4 }],
    },
    permissions: ["activity.groups.render/1", "activity.breakdown.render/1", "overview.all.read/1"],
  };
  expect(requiredMinor(mixed, inspector)).toBe(2);
  expect(requiredMinor(mixed, overview)).toBe(4);
  expect(requiredMinor(mixed, views)).toBe(0);
  expect(requiredMinor(mixed, { ...inspector, minor: 7,
    queries: inspector.queries.map(q => q.since ? { ...q, since: 7 } : q) })).toBe(7);
});

it("rejects malformed, ambiguous or unknown contracts as a whole without retry or private details", async () => {
  const invoke = setup();
  const row = inspector.queries[0];
  for (const bad of [null, [], {}, Array(17).fill(overview), [overview, overview], [null], [[]],
    [overview, { ...views, url: "hidden" }], [{ ...views, slot: "sessions.view/2" }],
    [{ ...views, queries: [] }], [{ ...inspector, queries: [row, row] }], [{ ...views, queries: Array(33).fill(row) }],
    ...[-1, "1", null, 1.5, 65536].map(minor => [{ ...inspector, minor }]),
    ...[null, {}, { ...row, url: "hidden" }, { ...row, query: "activity.unknown/1" },
      { ...row, permission: "activity.groups.render/1" }, views.queries[0],
      ...[-1, "0", true, 0.5, 3].map(since => ({ ...row, since })),
    ].map(query => [overview, views, { ...inspector, queries: [query] }]),
  ]) {
    invoke.mockClear().mockResolvedValueOnce(bad);
    await expect(readPackageContracts()).rejects.toThrow("Invalid extension contracts");
    expect(invoke).toHaveBeenCalledOnce();
  }
  invoke.mockClear().mockRejectedValueOnce("private details");
  await expect(readPackageContracts()).rejects.toThrow("Invalid extension contracts");
  expect(invoke).toHaveBeenCalledOnce();
});
