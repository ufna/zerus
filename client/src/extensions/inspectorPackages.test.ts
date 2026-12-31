// @vitest-environment happy-dom
import { createComponent, createRoot } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as bridge from "../bridge";
import { restoreSettings, settingsReady } from "../store/settings";
import { ExtensionsSection } from "../ui/screens/settings/Extensions";
import activity from "./examples/activity.json";
import groups from "./examples/activity-groups.json";
import sample from "./examples/inspector.json";
import { inspectorSources, useInspectorPackages } from "./inspectorPackages";
import { builtinPlan, defaultPlan, planOrder, savePlanOrder } from "./layouts";
import { packages, type InstalledPackage, type PackageManifest, type PackageSnapshot } from "./packages";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: ipc.listen }));

const progress = "package-progress", children = "package-subagents", breakdown = "package-activity", grouped = "package-groups";
const item = (id: string, enabled = true): InstalledPackage => ({
  source: "local", manifest: { ...sample, id } as PackageManifest,
  digest: "a".repeat(64), enabled, previous: null,
});
const a = item("studio.alpha"), b = item("studio.beta"), inactive = item("studio.inactive", false);
const windowCounts = { ...item(activity.id), manifest: activity as PackageManifest };
const custom = { ...item(groups.id), manifest: groups as PackageManifest };
let release: (() => void)[] = [];

afterEach(async () => {
  for (const dispose of release) dispose();
  release = [];
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.clearAllMocks();
  restoreSettings();
  await savePlanOrder(undefined);
});

it("attributes each requested slot once and cannot dispatch by query, scope or package ID alone", () => {
  const withParts = (id: string, ...edits: object[]): PackageManifest => ({
    ...a.manifest, id, contributes: edits.map(edit => ({ ...a.manifest.contributes[0], ...edit })),
  } as PackageManifest);
  expect(inspectorSources([
    withParts("bad", {}), withParts("studio.wrong", { scope: "all" }, { slot: "sessions.view/1" }, { query: "session.unknown/1" }),
    withParts("studio.alpha", {}, {}), b.manifest, windowCounts.manifest,
    withParts("studio.second", { query: "activity.breakdown/1" }, { query: "activity.breakdown/1" }),
    withParts("studio.foreign", { query: "activity.breakdown/1", scope: "all" }, { query: "activity.breakdown/1", slot: "sessions.view/1" }),
    withParts("studio.missing", { query: "activity.groups/1" }),
    withParts("studio.invalid", { query: "activity.groups/1", rules: { display: "bars", groups: [] } }),
    custom.manifest, { ...custom.manifest, id: "studio.another" },
  ])).toEqual({ [progress]: ["studio.alpha", "studio.beta"], [children]: ["studio.beta"],
    [breakdown]: ["studio.activity", "studio.second"], [grouped]: ["studio.groups", "studio.another"] });
});

it("shares the reader, manages card order across revocation and preserves dormant positions", async () => {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  let snapshot: PackageSnapshot = { packages: [a, b, inactive, windowCounts, custom], revision: 1 };
  let refresh!: () => void;
  const stop = vi.fn();
  ipc.listen.mockImplementation(async (name, callback) => {
    expect(name).toBe("extension-packages-changed");
    refresh = callback;
    return stop;
  });
  ipc.invoke.mockImplementation(async name => {
    if (name === "local_provider") return { available: true, providers: [] };
    expect(name).toBe("extension_packages_list");
    return snapshot;
  });
  const sources = createRoot(dispose => {
    release.push(dispose);
    return useInspectorPackages();
  });
  const host = document.createElement("div");
  document.body.append(host);
  release.push(render(() => createComponent(ExtensionsSection, {}), host));
  const select = (selector: string) => host.querySelector<HTMLElement>(selector)!;
  const parts = () => [...host.querySelectorAll<HTMLElement>(".extension-order li")].map(e => e.dataset.part);
  const change = async (rows: InstalledPackage[]) => {
    snapshot = { packages: rows, revision: snapshot.revision + 1 };
    refresh();
    await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(snapshot.revision));
  };
  await vi.waitFor(() => expect(sources()[progress]).toEqual(["studio.alpha", "studio.beta"]));
  select(".extension-more").click();
  select('[role=option][data-value="order"]').click();
  select(".extension-order .extension-filters button:last-child").click();
  expect(parts()).toEqual(defaultPlan);
  expect(select('[data-part="package-progress"] .chip').textContent).toBe("Local package");
  const search = select(".extension-tools input") as HTMLInputElement;
  const packageIds = () => [...host.querySelectorAll<HTMLElement>(".pkg-installed")].map(card => card.dataset.packageId);
  search.value = "Plan progress";
  search.dispatchEvent(new Event("input", { bubbles: true }));
  expect(packageIds()).toHaveLength(3);
  search.value = "Activity breakdown";
  search.dispatchEvent(new Event("input", { bubbles: true }));
  expect(packageIds()).toEqual([activity.id]);
  expect(select('[data-part="package-activity"]').textContent).toContain("Activity breakdown");
  expect(select('[data-part="package-groups"]').textContent).toContain("Activity groups");
  for (const term of ["Activity groups", "errors", "PostToolUseFailure", "Bars", "tools PreToolUse"]) {
    search.value = term;
    search.dispatchEvent(new Event("input", { bubbles: true }));
    expect(packageIds(), term).toEqual([groups.id]);
  }
  const moveUp = async (id: string) => {
    select('[data-part="' + id + '"] button').click();
    await vi.waitFor(() => expect(select(".extension-order ol").getAttribute("aria-busy")).toBe("false"));
  };
  await moveUp(progress);
  await moveUp(breakdown);
  await moveUp(grouped);
  const moved = [...builtinPlan.slice(0, -1), progress, "agents", children];
  expect(parts()).toEqual([...moved.slice(0, -1), breakdown, grouped, children]);
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke.mock.calls).toEqual([["local_provider", { request: { op: "list" } }], ["extension_packages_list"]]);
  await change([b, inactive]);
  expect(sources()[progress]).toEqual(["studio.beta"]);
  expect(sources()[breakdown]).toEqual([]);
  expect(sources()[grouped]).toEqual([]);
  expect(parts()).toEqual(moved);
  await change([inactive]);
  expect(sources()[children]).toEqual([]);
  expect(parts()).toEqual(builtinPlan);
  await moveUp("loops");
  expect(planOrder()).toEqual(["loops", "main", "goal", "plan", progress, "agents", breakdown, grouped, children]);
  await change([windowCounts]);
  expect(parts()).toEqual(["loops", "main", "goal", "plan", "agents", breakdown]);
  await change([custom]);
  expect(parts()).toEqual(["loops", "main", "goal", "plan", "agents", grouped]);
  await change([a, windowCounts, custom]);
  expect(parts()).toEqual(planOrder());
  expect(ipc.listen).toHaveBeenCalledOnce();
  release.pop()!();
  expect(stop).not.toHaveBeenCalled();
  release.pop()!();
  expect(stop).toHaveBeenCalledOnce();
  expect(packages.snapshot()).toBeUndefined();
});
