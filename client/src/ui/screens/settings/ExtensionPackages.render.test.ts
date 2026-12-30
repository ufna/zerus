// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { bus } from "../../../store/notices";
import * as sidePanel from "../../../store/inspector";
import { restoreSettings, setSetting } from "../../../store/settings";
import { detailTab, page, setDetailTab, setPage } from "../../../store/ui";
import * as bridge from "../../../bridge";
import { catalogPackageFor, extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import activity from "../../../extensions/examples/activity.json";
import groups from "../../../extensions/examples/activity-groups.json";
import messageMix from "../../../extensions/examples/message-mix-widget.json";
import toolOutcomes from "../../../extensions/examples/tool-outcomes-widget.json";
import outcomes from "../../../../../crates/extension-contract/examples/tool-outcomes.json";
import phaseProgress from "../../../../../crates/extension-contract/examples/phase-progress.json";
import board from "../../../../../crates/extension-contract/examples/board.json";
import workflow from "../../../../../crates/extension-contract/examples/workflow.json";
import studio from "../../../../../crates/extension-contract/examples/studio.json";
import mixed from "../../../extensions/examples/background.json";
import inspector from "../../../extensions/examples/inspector.json";
import sample from "../../../extensions/examples/fleet-review.json";
import { activePackages, packages, type InstalledPackage, type PackageChange, type PackageManifest,
  type PackageSnapshot } from "../../../extensions/packages";
import { ExtensionsSection } from "./Extensions";
import { LocalPackages } from "./ExtensionPackages";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(), listen: vi.fn(), providers: vi.fn().mockResolvedValue({ available: true, providers: [] }),
}));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: (cmd: string, ...args: unknown[]) =>
  cmd === "local_provider" ? ipc.providers(...args) : ipc.invoke(cmd, ...args) }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: ipc.listen }));
const first = { manifest: sample as PackageManifest, digest: "a".repeat(64) };
const cards = { manifest: inspector as PackageManifest, digest: "d".repeat(64) };
const counts = { manifest: activity as PackageManifest, digest: "e".repeat(64) };
const grouped = { manifest: groups as PackageManifest, digest: "f".repeat(64) };
const editedDigest = "9".repeat(64);
const phase = { manifest: phaseProgress as PackageManifest, digest: "c97a16c9ae71dca2ce9388649d3999a076a36649061d89e96c4f6aa63bed5224" };
const boardPackage = { manifest: board as PackageManifest, digest: "2b3efeb3cb486b3da0cf8ea8dcfcdce630a6acac7ebc832ea3b762de7362dd9c" };
const workflowPackage = { manifest: workflow as PackageManifest, digest: "46fd5a2f55f1963667bae6ffc4c451345aed3a1000987451df83d7463cda92a8" };
const messages = { manifest: messageMix as PackageManifest, digest: "6".repeat(64) };
const tools = { manifest: toolOutcomes as PackageManifest, digest: "7".repeat(64) };
const examples = [cards, counts, grouped, phase, boardPackage, workflowPackage, messages, tools];
const next = { manifest: { ...first.manifest, version: "0.2.0" }, digest: "b".repeat(64) };
const installed: InstalledPackage = { ...first, enabled: false, source: "local", previous: null };
let dispose: () => void;
const host = document.createElement("div");
function button(label: string) {
  return [...host.querySelectorAll("button")].find(b => b.textContent === label)!;
}
function write(input: string) {
  host.querySelector<HTMLDetailsElement>(".pkg-source")!.open = true;
  const field = host.querySelector("textarea")!;
  field.value = input;
  field.dispatchEvent(new Event("input", { bubbles: true }));
}

async function mount(initial: InstalledPackage[] = [], manager = false) {
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  let snapshot: PackageSnapshot = { packages: initial, revision: 1 };
  let edited: typeof grouped | undefined;
  let refresh!: () => void;
  const mutations: PackageChange[] = [];
  ipc.listen.mockImplementation(async (name, callback) => {
    expect(name).toBe("extension-packages-changed");
    refresh = callback;
    return () => {};
  });
  ipc.invoke.mockImplementation(async (name, payload) => {
    if (name === "extension_packages_list") return snapshot;
    if (name === "extension_package_preview") {
      if (payload.text === "invalid") throw "permissions";
      const example = examples.find(item => payload.text.includes(item.manifest.id));
      if (example === grouped && payload.text !== JSON.stringify(groups, null, 2)) {
        edited = { manifest: JSON.parse(payload.text), digest: editedDigest };
        return edited;
      }
      if (example) return example;
      if (payload.text.includes(mixed.id)) return { manifest: mixed, digest: "c".repeat(64) };
      return payload.text.includes("0.2.0") ? next : first;
    }
    if (name !== "extension_package_change") throw new Error(name);
    mutations.push(payload.change);
    const change = payload.change as PackageChange;
    const paused = snapshot.packages.find(item => item.manifest.id === change.id && item.incompatible);
    if (change.action === "disable" && paused?.incompatible) {
      snapshot = { packages: [{ ...paused, incompatible: { ...paused.incompatible, wasEnabled: false } }],
        revision: snapshot.revision + 1 };
      refresh();
      return snapshot;
    }
    const example = examples.find(item => item.manifest.id === change.id);
    const current = { ...installed, ...(example === grouped && edited ? edited : example) };
    const updated = example === grouped ? { ...current, previous: grouped } : { ...installed, ...next, previous: first };
    const rows = change.action === "remove" ? [] : change.action === "update" ? [updated]
      : [{ ...current, enabled: change.action === "enable" }];
    snapshot = { packages: rows, revision: snapshot.revision + 1 };
    refresh();
    return snapshot;
  });
  document.body.append(host);
  dispose = render(() => manager ? createComponent(ExtensionsSection, {}) : createComponent(LocalPackages, {}), host);
  if (manager) {
    await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
    expect(ipc.providers).toHaveBeenCalledExactlyOnceWith({ request: { op: "list" } });
  } else await vi.waitFor(() => expect(button("Import JSON…").disabled).toBe(false));
  return { mutations, externalChange: () => { snapshot = { ...snapshot, revision: 2 }; refresh(); } };
}

afterEach(() => {
  dispose?.();
  bus.clearNotice("extension-package-change");
  restoreSettings();
  host.remove();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("shows only the ordinary board workflow for a package with a retired planner", async () => {
  const target = { ...installed, enabled: true, manifest: studio as PackageManifest, digest: "5".repeat(64) };
  const { mutations } = await mount([target]);
  expect(host.querySelector(".xb-workflow")?.textContent).toContain("Workflow for new tasks");
  expect(host.textContent).not.toContain("Team workspace");
  expect(host.textContent).not.toContain("Automatic assignment");
  expect(button("Open team workspace")).toBeUndefined();
  expect(mutations).toEqual([]);
  expect(ipc.invoke.mock.calls.some(call => call[0] === "extension_board")).toBe(false);
});

it("distinguishes keeping board tasks on disable from permanently detaching them on removal", async () => {
  const { mutations } = await mount([{ ...installed, ...boardPackage, enabled: true }]);
  const card = host.querySelector<HTMLElement>(".pkg-installed")!;
  expect(card.textContent).toContain("Local task board, Linked board tasks");
  expect(card.textContent).toContain("Disabling the package keeps your board tasks.");
  expect(card.textContent).toContain("Show a local task board");
  expect(card.textContent).toContain("Show board tasks linked to this conversation");
  expect(card.textContent).not.toContain("Unknown permission");
  button("Disable").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  button("Remove…").click();
  const dialog = host.querySelector("dialog")!;
  expect(dialog.textContent).toContain("Matching the assignee alone is never enough.");
  expect(dialog.textContent).toContain("The package cannot read them or your messages.");
  expect(dialog.querySelector(".pkg-outcome")?.textContent).toContain("disconnects its board, including pending work.");
  button("Cancel").click();
  expect(mutations.map(m => m.action)).toEqual(["disable"]);
  expect(ipc.invoke.mock.calls.some(call => call[0] === "extension_board")).toBe(false);
});

it("explains workflow routing before an update without reading a board", async () => {
  const prior = { ...workflowPackage, digest: "f".repeat(64), manifest: { ...workflowPackage.manifest, version: "0.9.0" } };
  const { mutations } = await mount([{ ...installed, ...prior }]);
  expect(host.querySelector(".pkg-installed .xb-workflow")?.textContent).toContain("Workflow for new tasks");
  button("Import JSON…").click();
  write(JSON.stringify(workflow));
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("dialog .xb-workflow")).toBeTruthy());
  const dialog = host.querySelector("dialog")!;
  expect(dialog.textContent).toContain("Up to 2 rounds");
  expect(dialog.textContent).toContain("Existing tasks keep their workflow.");
  expect(dialog.querySelectorAll(".xb-workflow li")[1].textContent).toContain("Rework starts at implement");
  expect(mutations).toEqual([]);
  expect(ipc.invoke.mock.calls.some(call => call[0] === "extension_board")).toBe(false);
});

it("warns before removing a board kept in the rollback copy", async () => {
  const manifest = { ...installed.manifest, id: board.id, version: "2.0.0" };
  const { mutations } = await mount([{ ...installed, manifest, previous: boardPackage }]);
  button("Remove…").click();
  expect(host.querySelector(".pkg-outcome")?.textContent).toContain("Reinstalling starts a new board.");
  button("Cancel").click();
  expect(mutations).toEqual([]);
});

it("keeps the warning when both recent versions omit a previously attached board", async () => {
  const { mutations } = await mount([{ ...installed, ...next, previous: first, boardAttached: true }]);
  button("Remove…").click();
  expect(host.querySelector(".pkg-outcome")?.textContent).toContain("permanently disconnects its board");
  button("Cancel").click();
  expect(mutations).toEqual([]);
});

it("keeps installed controls visible and exposes exact dependencies, permissions and fingerprint without more reads", async () => {
  const entry = extensionCatalog.find((item): item is CatalogPackage => item.kind === "package" && item.id === sample.id)!;
  const exact = { ...installed, digest: entry.reference.digest, enabled: true };
  const { mutations } = await mount([exact]);
  const copy = vi.spyOn(bridge, "copyVerbatim").mockResolvedValue();
  const card = host.querySelector<HTMLElement>(".pkg-installed")!;
  expect(card.dataset.packageId).toBe(sample.id);
  expect(card.getAttribute("tabindex")).toBe("-1");
  expect(card.textContent).toContain(entry.title);
  expect(card.textContent).toContain(entry.description);
  expect(card.textContent).toContain("Enabled");
  expect(card.textContent!.split(sample.id)).toHaveLength(2);
  expect(card.textContent!.split(sample.version)).toHaveLength(2);
  const toggle = card.querySelector<HTMLButtonElement>("button[aria-expanded]")!;
  const body = card.querySelector(".pkg-details")!;
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(body.closest("[hidden]")).toBeTruthy();
  for (const label of ["Disable", "Copy JSON", "Remove…"]) {
    expect(card.contains(button(label))).toBe(true);
    expect(button(label).closest("[hidden]")).toBeNull();
  }
  button("Copy JSON").click();
  await vi.waitFor(() => expect(button("Copied")).toBeTruthy());
  expect(copy).toHaveBeenCalledExactlyOnceWith(JSON.stringify(sample, null, 2));
  toggle.click();
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  expect(body.closest("[hidden]")).toBeNull();
  expect(body.textContent).toContain("Capabilities");
  expect(body.textContent).toContain("Dependencies");
  expect(body.textContent).toContain("Extensions API 1");
  const dependencies = body.querySelector<HTMLDetailsElement>("details.pkg-dependencies")!;
  expect(dependencies.open).toBe(false);
  expect(dependencies.querySelector("summary")?.textContent).toBe("Dependencies");
  dependencies.open = true;
  expect([...body.querySelectorAll(".pkg-dependencies code")].map(el => el.textContent)).toEqual(sample.requires.features);
  expect(body.textContent).toContain("Count sessions needing attention");
  expect([...body.querySelectorAll(".pkg-permissions code, .pkg-fingerprint code")].map(el => el.textContent)).toEqual([
    ...sample.permissions, "SHA-256 " + exact.digest,
  ]);
  toggle.click();
  expect(body.closest("[hidden]")).toBeTruthy();
  expect(mutations).toEqual([]);
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke).toHaveBeenCalledExactlyOnceWith("extension_packages_list");
});

it("uses the actual ID and contribution summary for modified and personal packages", async () => {
  const entry = extensionCatalog.find((item): item is CatalogPackage => item.kind === "package" && item.id === sample.id)!;
  const custom = { ...installed, manifest: { ...mixed, id: "local.team" } as PackageManifest };
  await mount([installed, custom]);
  const [changed, personal] = host.querySelectorAll<HTMLElement>(".pkg-installed");
  expect(changed.textContent).not.toContain(entry.title);
  expect(changed.textContent).not.toContain(entry.description);
  expect(changed.textContent!.split(sample.id)).toHaveLength(2);
  expect(changed.textContent).toContain("Needs attention, Sessions without current data");
  expect(changed.textContent).toContain("Disabled");
  expect(personal.textContent!.split(custom.manifest.id)).toHaveLength(2);
  expect(personal.textContent).toContain("Needs attention, Background sessions");
  expect([...personal.querySelectorAll(".pkg-dependencies code")].map(el => el.textContent)).toEqual(mixed.requires.features);
  const exact = { manifest: entry.manifest, digest: entry.reference.digest };
  expect(catalogPackageFor(exact)).toBe(entry);
  for (const manifest of [
    { ...entry.manifest, id: "local.other" }, { ...entry.manifest, version: "0.1.1" },
    { ...entry.manifest, permissions: [...entry.manifest.permissions].reverse() },
  ]) expect(catalogPackageFor({ ...exact, manifest })).toBeUndefined();
  expect(ipc.invoke).toHaveBeenCalledOnce();
});

it("reads slot versions only on opening package compatibility and shows the higher explicit minimum", async () => {
  const slot = "session.inspector/1";
  const manifest = { ...counts.manifest, requires: { ...counts.manifest.requires, minimum: [{ slot, minor: 2 }] } };
  const { mutations } = await mount([{ ...installed, ...counts, manifest }]);
  const card = host.querySelector<HTMLElement>(".pkg-installed")!;
  card.querySelector<HTMLButtonElement>("button[aria-expanded]")!.click();
  const details = card.querySelector<HTMLDetailsElement>(".package-compatibility")!;
  expect(details.open).toBe(false);
  expect(details.textContent).toContain("Package compatibility");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  let finish!: (value: object[]) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<object[]>(resolve => { finish = resolve; }));
  details.open = true;
  details.dispatchEvent(new Event("toggle"));
  details.dispatchEvent(new Event("toggle"));
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_package_contracts"]]);
  finish([
    { slot: "overview.metric/1", minor: 0, queries: [
      { query: "overview.all/1", since: 0, permission: "overview.all.read/1" },
    ] },
    { slot, minor: 3, queries: [
      { query: "activity.breakdown/1", since: 1, permission: "activity.breakdown.render/1" },
      { query: "activity.groups/1", since: 3, permission: "activity.groups.render/1" },
    ] },
  ]);
  expect(details.querySelector("[role=status]")?.textContent).toBe("Checking…");
  await vi.waitFor(() => expect(details.textContent).toContain("This version of Zerus supports the features in this package."));
  expect([...details.querySelectorAll("thead th")].map(node => node.textContent)).toEqual([
    "Capabilities", "Required version", "Available version",
  ]);
  expect([...details.querySelectorAll("tbody td")].map(node => node.textContent)).toEqual(["1.2", "1.3"]);
  expect(details.textContent).toContain("Session side panel");
  expect(details.textContent).not.toContain("Overview metrics");
  expect(details.textContent).not.toContain("/1");
  details.open = false;
  details.dispatchEvent(new Event("toggle"));
  details.open = true;
  details.dispatchEvent(new Event("toggle"));
  expect(ipc.invoke).toHaveBeenCalledTimes(2);
  expect(mutations).toEqual([]);
});

it("keeps an incomplete version comparison inconclusive and explains a higher requirement on retry", async () => {
  const slot = "session.inspector/1";
  const manifest = { ...counts.manifest, requires: { ...counts.manifest.requires, minimum: [{ slot, minor: 3 }] } };
  const { mutations } = await mount([{ ...installed, ...counts, manifest,
    incompatible: { slot, required: 3, supported: 2, wasEnabled: true } }]);
  const card = host.querySelector<HTMLElement>(".pkg-installed")!;
  card.querySelector<HTMLButtonElement>(".extension-disclosure")!.click();
  const details = card.querySelector<HTMLDetailsElement>(".package-compatibility")!;
  const incomplete = { slot, minor: 2, queries: [
    { query: "activity.groups/1", since: 2, permission: "activity.groups.render/1" },
  ] };
  ipc.invoke.mockResolvedValueOnce([incomplete]);
  details.open = true;
  details.dispatchEvent(new Event("toggle"));
  await vi.waitFor(() => expect(details.querySelector("[role=alert]")).not.toBeNull());
  expect(details.querySelector("table")).toBeNull();
  ipc.invoke.mockResolvedValueOnce([{ ...incomplete, queries: [
    ...incomplete.queries, { query: "activity.breakdown/1", since: 1, permission: "activity.breakdown.render/1" },
  ] }]);
  details.querySelector<HTMLButtonElement>("button")!.click();
  await vi.waitFor(() => expect(details.textContent).toContain("Update Zerus to use this package."));
  expect([...details.querySelectorAll("tbody td")].map(node => node.textContent)).toEqual(["1.3", "1.2"]);
  expect(details.textContent).not.toContain("/1");
  expect(mutations).toEqual([]);
});

it("reports an exact slot version refusal at import without disclosing native text or offering an install", async () => {
  const { mutations } = await mount();
  const mismatch = { slot: "session.inspector/1", required: 3, supported: 2 };
  const text = JSON.stringify({ ...groups, requires: { ...groups.requires, minimum: [{ slot: mismatch.slot, minor: 3 }] } });
  button("Import JSON…").click();
  write(text);
  ipc.invoke.mockRejectedValueOnce(mismatch);
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("dialog [role=alert]")?.textContent)
    .toContain("Session side panel requires API 1.3. This computer supports 1.2."));
  expect(host.querySelector("textarea")?.value).toBe(text);
  expect(button("Install")).toBeUndefined();
  ipc.invoke.mockRejectedValueOnce({ ...mismatch, error: "private details" });
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("dialog [role=alert]")?.textContent).toContain("Could not verify"));
  expect(host.textContent).not.toContain("private details");
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_package_preview", { text }], ["extension_package_preview", { text }],
  ]);
  expect(mutations).toEqual([]);
});

it("offers an explicit permanent disable for a paused copy and blocks an unsupported rollback", async () => {
  const reason = { slot: "session.inspector/1", required: 3, supported: 2 };
  const floor = (manifest: PackageManifest, minor: number) => ({
    ...manifest, requires: { ...manifest.requires, minimum: [{ slot: reason.slot, minor }] },
  });
  const paused = {
    ...installed, ...grouped, manifest: floor(grouped.manifest, 3), incompatible: { ...reason, wasEnabled: true },
    previous: { ...counts, manifest: { ...floor(counts.manifest, 4), id: grouped.manifest.id, version: "0.0.1" } },
    rollbackIncompatible: { ...reason, required: 4 },
  };
  const { mutations } = await mount([paused]);
  const card = () => host.querySelector<HTMLElement>(".pkg-installed")!;
  expect(activePackages()).toEqual([]);
  expect(card().textContent).toContain("Newer API required");
  expect(card().textContent).toContain("Paused here.");
  expect(card().textContent).toContain("Session side panel requires API 1.3. This computer supports 1.2.");
  card().querySelector<HTMLButtonElement>("button[aria-expanded]")!.click();
  expect(card().textContent).toContain("Rollback unavailable.");
  expect(card().textContent).toContain("Session side panel requires API 1.4. This computer supports 1.2.");
  for (const label of ["Enable", "Roll back…", "Edit groups…"]) expect(button(label)).toBeUndefined();
  expect(mutations).toEqual([]);
  button("Disable").click();
  await vi.waitFor(() => expect(card().textContent).not.toContain("Paused here."));
  expect(card().textContent).toContain("Newer API required");
  for (const label of ["Disable", "Enable", "Roll back…", "Edit groups…"]) expect(button(label)).toBeUndefined();
  expect(button("Remove…")).toBeTruthy();
  expect(activePackages()).toEqual([]);
  expect(mutations).toStrictEqual([{ action: "disable", id: grouped.manifest.id, current: grouped.digest, revision: 1 }]);
});

it("keeps a compatible rollback available while the current package requires a newer API", async () => {
  const manifest = { ...next.manifest, requires: { ...next.manifest.requires, minimum: [{ slot: "overview.metric/1", minor: 1 }] } };
  const { mutations } = await mount([{ ...installed, ...next, manifest, previous: first,
    incompatible: { slot: "overview.metric/1", required: 1, supported: 0, wasEnabled: false } }]);
  expect(button("Enable")).toBeUndefined();
  expect(button("Disable")).toBeUndefined();
  button("Roll back…").click();
  expect(host.querySelector("dialog")?.textContent).toContain("Replacing installed version 0.2.0");
  button("Cancel").click();
  expect(mutations).toEqual([]);
});

it("reviews exactly what is submitted, enables separately, and requires explicit removal", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  const examples = host.querySelector<HTMLDetailsElement>("details.pkg-examples")!;
  const editor = host.querySelector<HTMLDetailsElement>("details.pkg-source")!;
  expect(examples.open).toBe(false);
  expect(editor.open).toBe(false);
  examples.open = true;
  button("Load example").click();
  expect(examples.open).toBe(false);
  expect(editor.open).toBe(true);
  expect(document.activeElement).toBe(editor.querySelector("textarea"));
  const input = host.querySelector("textarea")!.value;
  expect(JSON.parse(input)).toEqual(sample);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  expect(document.activeElement).toBe(host.querySelector("#pkg-title"));
  expect(host.querySelector(".pkg-identity h3")?.textContent).toBe(sample.id);
  expect(host.querySelector(".pkg-grants h4")?.textContent).toBe("What this package can show");
  expect(host.querySelector(".pkg-added")).toBeNull();
  expect(host.querySelector(".pkg-grants")?.textContent).toContain("Count sessions needing attention");
  expect(host.querySelector(".pkg-grants")?.textContent).not.toContain("overview.attention.read/1");
  expect(host.querySelector(".pkg-details details[open]")).toBeNull();
  expect(host.querySelector("dialog")?.textContent).toContain("Needs attention");
  expect(button("Edit groups…")).toBeUndefined();
  expect(host.querySelector("dialog")?.textContent).toContain("Sessions without current data");
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(button("Edit groups…")).toBeUndefined();
  expect(mutations).toEqual([{ action: "install", id: sample.id, text: input, digest: first.digest, revision: 1 }]);
  expect(activePackages()).toEqual([]);
  button("Enable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([sample]));
  button("Disable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([]));
  button("Remove…").click();
  button("Cancel").click();
  expect(mutations.map(m => m.action)).toEqual(["install", "enable", "disable"]);
  button("Remove…").click();
  button("Remove").click();
  await vi.waitFor(() => expect(host.querySelector(".pkg-installed")).toBeNull());
  expect(mutations.at(-1)).toEqual({ action: "remove", revision: 4, id: sample.id, current: first.digest });
});

it("keeps a chosen file private until review, clears a failed selection and only names exact bundled contents", async () => {
  const entry = extensionCatalog.find((item): item is CatalogPackage => item.kind === "package" && item.id === sample.id)!;
  const { mutations } = await mount();
  button("Import JSON…").click();
  const picker = host.querySelector<HTMLInputElement>("dialog [type=file]")!;
  const choose = (file: File) => {
    Object.defineProperty(picker, "files", { configurable: true, value: [file] });
    picker.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const text = JSON.stringify(sample);
  choose(new File([text], "test.json"));
  await vi.waitFor(() => expect(host.querySelector(".pkg-pick bdi")?.textContent).toBe("test.json"));
  expect(host.querySelector("dialog details[open]")).toBeNull();
  expect(ipc.invoke).toHaveBeenCalledOnce();
  choose(new File([new Uint8Array([0xff])], "corrupt.json"));
  await vi.waitFor(() => expect(host.querySelector("dialog [role=alert]")).toBeTruthy());
  expect(host.querySelector(".pkg-pick bdi")).toBeNull();
  expect(button("Review package").disabled).toBe(true);
  choose(new File([text], "test.json"));
  await vi.waitFor(() => expect(button("Review package").disabled).toBe(false));
  ipc.invoke.mockResolvedValueOnce({ ...first, digest: entry.reference.digest });
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector(".pkg-identity h3")?.textContent).toBe(entry.title));
  expect(host.querySelector(".pkg-identity")?.textContent).toContain(sample.id);
  expect(host.querySelector(".pkg-identity")?.textContent).toContain(entry.description);
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_preview", { text });
  button("Back").click();
  expect(host.querySelector<HTMLDetailsElement>(".pkg-source")!.open).toBe(true);
  expect(host.querySelector("textarea")?.value).toBe(text);
  expect(mutations).toEqual([]);
});

it("names only the new access first when adding a background filter to two existing counters", async () => {
  const { mutations } = await mount([installed]);
  const manifest = {
    ...sample, version: "0.2.0",
    requires: { extensions: 1, features: ["overview.metric/1", "sessions.view/1", "overview.attention/1",
      "overview.offline/1", "sessions.background/1"] },
    contributes: [...sample.contributes, mixed.contributes[1]],
    permissions: [...sample.permissions, "sessions.view.render/1"],
  };
  button("Import JSON…").click();
  write(JSON.stringify(manifest));
  ipc.invoke.mockResolvedValueOnce({ ...next, manifest });
  button("Review package").click();
  await vi.waitFor(() => expect(button("Update")).toBeTruthy());
  const groups = [...host.querySelectorAll(".pkg-grants section")].map(group => [
    group.querySelector("h4")?.textContent, ...[...group.querySelectorAll("li")].map(row => row.textContent),
  ]);
  expect(groups).toEqual([
    ["Added permissions", "Show background sessions"],
    ["Unchanged permissions", "Count sessions needing attention", "Count sessions without current data"],
  ]);
  expect([...host.querySelectorAll("dialog .pkg-permissions code")].map(row => row.textContent))
    .toEqual(manifest.permissions);
  expect(mutations).toEqual([]);
});

it("compares changed permissions in both directions for update and rollback without writing", async () => {
  const newer = { ...next, manifest: { ...mixed, id: sample.id, version: "0.2.0" } as PackageManifest };
  const { mutations } = await mount([{ ...installed, ...newer, previous: first }]);
  button("Roll back…").click();
  expect(host.querySelector(".pkg-added li")?.textContent).toBe("Count sessions without current data");
  expect(host.querySelector(".pkg-removed li")?.textContent).toBe("Show background sessions");
  button("Cancel").click();
  button("Import JSON…").click();
  const later = { ...first, manifest: { ...sample, version: "0.3.0" } as PackageManifest };
  write(JSON.stringify(later.manifest));
  ipc.invoke.mockResolvedValueOnce(later);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Update")).toBeTruthy());
  expect(host.querySelector(".pkg-added li")?.textContent).toBe("Count sessions without current data");
  expect(host.querySelector(".pkg-removed li")?.textContent).toBe("Show background sessions");
  expect(host.querySelectorAll(".pkg-added")).toHaveLength(1);
  expect(mutations).toEqual([]);
});

it("shows replacement and rollback versions and pins both digests for an update", async () => {
  const { mutations } = await mount([{ ...installed, enabled: true }]);
  button("Import JSON…").click();
  write("invalid");
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("[role=alert]")?.textContent).toContain("permissions"));
  write(JSON.stringify(next.manifest));
  button("Review package").click();
  await vi.waitFor(() => expect(button("Update")).toBeTruthy());
  expect(host.querySelector("dialog")?.textContent).toContain("Replacing installed version 0.1.0");
  expect([...host.querySelectorAll(".pkg-grants h4")].map(h => h.textContent)).toEqual(["Unchanged permissions"]);
  button("Back").click();
  expect(button("Update")).toBeUndefined();
  button("Review package").click();
  await vi.waitFor(() => expect(button("Update")).toBeTruthy());
  button("Update").click();
  await vi.waitFor(() => expect(button("Roll back…")).toBeTruthy());
  expect(activePackages()).toEqual([]);
  expect(mutations[0]).toMatchObject({ action: "update", current: first.digest, digest: next.digest, revision: 1 });
  button("Roll back…").click();
  expect(host.querySelector("dialog")?.textContent).toContain("Replacing installed version 0.2.0");
  expect(host.querySelector("dialog .chip")?.textContent).toBe("0.1.0");
  button("Roll back").click();
  await vi.waitFor(() => expect(button("Roll back…")).toBeUndefined());
  expect(mutations[1]).toEqual({ action: "rollback", current: next.digest, revision: 2, id: sample.id });
});

it("cannot remove a changed installation with a stale dialog", async () => {
  const { mutations, externalChange } = await mount([installed]);
  button("Remove…").click();
  externalChange();
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(2));
  expect(button("Remove").disabled).toBe(true);
  button("Remove").click();
  expect(mutations).toEqual([]);
});

it("reviews a mixed package with separate host labels and discards the old review on edit", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  button("Background view example").click();
  expect(JSON.parse(host.querySelector("textarea")!.value)).toEqual(mixed);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const labels = () => [...host.querySelectorAll("dialog .pkg-capabilities li")].map(el => el.textContent);
  expect(labels()).toEqual(["Needs attention", "Background sessions on connected computers"]);
  button("Back").click();
  button("Load example").click();
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  expect(labels()).toEqual(["Needs attention", "Sessions without current data"]);
  expect(mutations).toEqual([]);
});

it("shows shared reader costs without new subscriptions, commands or raw session data", async () => {
  const extra = { ...mixed, id: "another.view" } as PackageManifest;
  const before = packages.diagnostics();
  await mount([{ ...installed, enabled: true, manifest: mixed as PackageManifest },
    { ...installed, enabled: true, manifest: extra }]);
  const details = host.querySelector<HTMLDetailsElement>(".pkg-diagnostics")!;
  details.open = true;
  details.dispatchEvent(new Event("toggle"));
  expect(details.textContent).toContain("2 of 2 packages enabled");
  expect(details.textContent).toContain("Several packages share");
  expect(packages.diagnostics()).toMatchObject({ viewers: 1, subscribed: true, pending: 0, reads: before.reads + 1 });
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke).toHaveBeenCalledOnce();
  dispose();
  expect(packages.diagnostics()).toMatchObject({ viewers: 0, subscribed: false, pending: 0 });
});

it("reviews the gated team phase card separately from the session inspector", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  write(JSON.stringify(phaseProgress));
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const dialog = host.querySelector("dialog")!;
  expect(dialog.textContent).toContain("Team phases");
  expect(dialog.textContent).toContain("Phase progress");
  expect(dialog.textContent).toContain("In Agent Teams preview");
  expect(dialog.textContent).toContain("Show progress for the selected team phase");
  expect(dialog.textContent).toContain("teams.progress.render/1");
  expect(dialog.textContent).not.toContain("Session side panel");
  expect(mutations).toEqual([]);
});

it("reviews exactly the selected-session counts, installs disabled and shows the same grants in the list", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  button("Side panel example").click();
  const input = host.querySelector("textarea")!.value;
  expect(JSON.parse(input)).toEqual(inspector);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const check = (selector: string) => {
    const details = host.querySelector(selector)!;
    const owner = details.closest(".pkg-installed") ?? details;
    expect(owner.textContent).toContain("studio.inspector");
    expect(owner.textContent).toContain("0.1.0");
    expect(details.textContent).toContain("Zerus shows counts for the selected session in the side panel.");
    expect(details.textContent).toContain("The package receives no session text.");
    expect([...details.querySelectorAll(".pkg-capabilities li")].map(el => el.textContent)).toEqual(["Plan progress", "Subagent activity"]);
    expect([...details.querySelectorAll(".pkg-permissions code, .pkg-fingerprint code")].map(el => el.textContent))
      .toEqual(["session.progress.render/1", "session.subagents.render/1", "SHA-256 " + cards.digest]);
    expect(details.textContent).not.toContain("Background sessions");
    expect(details.textContent).not.toContain("Overview totals");
    expect(details.textContent).not.toContain("256 recent entries");
    expect(details.textContent).not.toContain("snapshot for comparison");
  };
  check("dialog .pkg-details");
  expect(host.querySelector("dialog .notice")?.textContent).toContain("Starts disabled.");
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(mutations).toEqual([{ action: "install", id: inspector.id, text: input, digest: cards.digest, revision: 1 }]);
  expect(activePackages()).toEqual([]);
  check(".pkg-installed .pkg-details");
  button("Enable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([inspector]));
  const diagnostics = host.querySelector<HTMLDetailsElement>(".pkg-diagnostics")!;
  diagnostics.open = true;
  diagnostics.dispatchEvent(new Event("toggle"));
  expect(diagnostics.textContent).toContain("1 of 1 packages enabled");
  expect(diagnostics.textContent).toContain("Side panel cards enabled by packages (2)");
  expect(diagnostics.textContent).not.toContain("Several packages share the Background filter.");
  button("Disable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([]));
  expect(mutations.map(m => m.action)).toEqual(["install", "enable", "disable"]);
});

it.each([messageMix, toolOutcomes])("reviews $id as a local widget, installs disabled and shows every view", async manifest => {
  const { mutations } = await mount();
  const { id, widget } = manifest.contributes[0];
  button("Import JSON…").click();
  expect([...host.querySelectorAll(".pkg-examples button")].map(b => b.textContent)).toContain(widget.title + " widget example");
  button(widget.title + " widget example").click();
  const input = host.querySelector("textarea")!.value;
  expect(JSON.parse(input)).toEqual(manifest);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const details = host.querySelector("dialog .pkg-details")!;
  expect(details.querySelector(".pkg-placement")?.textContent).toContain("Session side panel, Widgets tab");
  expect(details.querySelector(".pkg-placement strong")?.textContent).toBe(widget.title);
  expect(details.querySelector(".pkg-permissions code")?.textContent).toBe("activity.counts.render/1");
  expect(details.textContent).toContain("The local command " + id + " switches between views.");
  expect(details.textContent).toContain("The package receives no session text.");
  expect(details.textContent).toContain("256 recent entries already loaded in Activity");
  expect(details.textContent).not.toContain("retained history");
  expect(details.textContent).not.toContain("Unchanged permissions");
  const views = [...details.querySelectorAll(".pkg-rules")];
  expect(views.map(view => view.previousElementSibling?.textContent)).toEqual(widget.views.map(v => v.name));
  for (const [i, view] of widget.views.entries()) {
    expect([...views[i].querySelectorAll("dt")].map(el => el.textContent)).toEqual(view.rows.map(r => r.label));
    expect([...views[i].querySelectorAll("dd")].map(el => el.textContent)).toEqual(view.rows.map(r =>
      r.of ? r.count.join(" + ") + " out of " + r.of.join(" + ") : r.count.join(" + ")));
  }
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(mutations).toMatchObject([{ action: "install", id: manifest.id, text: input }]);
  expect(activePackages()).toEqual([]);
  button("Enable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([manifest]));
});

it("searches unlisted widget text and event kinds without reading or previewing packages again", async () => {
  await mount([{ ...installed, ...tools }, { ...installed, ...messages }], true);
  const input = host.querySelector<HTMLInputElement>(".extension-tools input")!;
  for (const [query, id] of [
    ["tool outcomes", toolOutcomes.id], ["Failure count", toolOutcomes.id], ["PostToolUse", toolOutcomes.id],
    ["Message mix", messageMix.id], ["Total messages", messageMix.id], ["AgentMessage", messageMix.id],
  ]) {
    input.value = query;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect([...host.querySelectorAll(".pkg-installed")].map(el => el.getAttribute("data-package-id"))).toEqual([id]);
  }
  expect(ipc.invoke).toHaveBeenCalledOnce();
});

it("allows only current widget links to navigate to their declared session surfaces", async () => {
  const old = page(), tab = detailTab();
  const notice = () => bus.notices().find(n => n.key === "extension-package-change");
  try {
    setPage("settings");
    setDetailTab("activity");
    await setSetting("client/extensionPackageNotices", true, { persist: false });
    await mount([{ ...installed, ...messages }]);
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.actions?.map(action => action.label)).toEqual(["Widgets", "Plan & agents"]));
    const stale = notice()!.actions![0];
    button("Disable").click();
    await vi.waitFor(() => expect(notice()?.text).toBe("Package disabled."));
    await stale.run();
    expect(detailTab()).toBe("activity");
    expect(page()).toBe("settings");
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.actions).toHaveLength(2));
    await notice()!.actions![0].run();
    expect(detailTab()).toBe("widgets");
    expect(page()).toBe("sessions");
  } finally { setDetailTab(tab); setPage(old); }
});

it("reviews only loaded Activity counts and keeps the device comparison manageable after removal", async () => {
  const { mutations } = await mount([], true);
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  host.querySelector<HTMLButtonElement>('[role=option][data-value="packages"]')!.click();
  button("Import JSON…").click();
  button("Activity example").click();
  const input = host.querySelector("textarea")!.value;
  expect(JSON.parse(input)).toEqual(activity);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const details = host.querySelector("dialog .pkg-details")!;
  expect(details.querySelector(".pkg-capabilities li")?.textContent).toBe("Activity breakdown");
  expect(details.textContent).toContain("The package receives no session text.");
  expect(details.textContent).toContain("256 recent entries already loaded in Activity, excluding inherited entries.");
  expect(details.textContent).toContain("Only you can start a separate count of retained history on this computer.");
  expect(details.textContent).toContain("You can save an anonymous snapshot for comparison. The package cannot read it.");
  expect(details.querySelector(".pkg-permissions code")?.textContent).toBe("activity.breakdown.render/1");
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(mutations).toEqual([{ action: "install", id: activity.id, revision: 1, digest: counts.digest, text: input }]);
  expect(activePackages()).toEqual([]);
  button("Enable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([activity]));
  const diagnostics = host.querySelector<HTMLDetailsElement>(".pkg-diagnostics")!;
  diagnostics.open = true;
  diagnostics.dispatchEvent(new Event("toggle"));
  expect(diagnostics.textContent).toContain("Side panel cards enabled by packages (1)");
  expect(host.querySelector(".ipkg-snapshot")).toBeNull();
  await setSetting("client/activitySnapshot", JSON.stringify({
    version: 1, at: 123456789, prompts: 1, replies: 2, tools: 3, other: 4, truncated: false,
  }), { persist: false });
  const saved = host.querySelector<HTMLDetailsElement>(".ipkg-snapshot")!;
  const savedCounts = () => [...saved.querySelectorAll("dd")].map(el => el.textContent);
  expect(savedCounts()).toEqual(["1", "2", "3", "4"]);
  expect(saved.closest(".pkg-installed")).toBeNull();
  button("Disable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([]));
  button("Remove…").click();
  button("Remove").click();
  await vi.waitFor(() => expect(host.querySelector(".pkg-installed")).toBeNull());
  const search = host.querySelector<HTMLInputElement>(".extension-tools input")!;
  search.value = "Saved Activity snapshot";
  search.dispatchEvent(new Event("input", { bubbles: true }));
  expect(host.querySelector(".ipkg-snapshot")).toBe(saved);
  saved.open = true;
  button("Delete snapshot…").click();
  expect(saved.textContent).toContain("Delete the saved counts on this device?");
  button("Cancel").click();
  expect(savedCounts()).toEqual(["1", "2", "3", "4"]);
  button("Delete snapshot…").click();
  button("Delete").click();
  await vi.waitFor(() => expect(host.querySelector(".ipkg-snapshot")).toBeNull());
  expect(mutations.map(m => m.action)).toEqual(["install", "enable", "disable", "remove"]);
  expect([...new Set(ipc.invoke.mock.calls.map(([name]) => name))]).toEqual([
    "extension_packages_list", "extension_package_preview", "extension_package_change",
  ]);
});

it("reviews each group and event kind before installation and leaves custom counts out of snapshots", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  button("Groups example").click();
  const input = host.querySelector("textarea")!.value;
  expect(JSON.parse(input)).toEqual(groups);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  const check = (selector: string) => {
    const details = host.querySelector(selector)!;
    expect(details.querySelector(".pkg-capabilities li")?.textContent).toBe("Activity groups");
    expect(details.querySelector(".pkg-permissions code")?.textContent).toBe("activity.groups.render/1");
    expect(details.textContent).toContain("256 recent entries already loaded in Activity, excluding inherited entries.");
    expect(details.textContent).toContain("A Stop event with an assistant message counts as AgentMessage.");
    expect(details.textContent).toContain("Snapshots exclude custom groups.");
    expect(details.textContent).not.toContain("You can save an anonymous snapshot");
    const rows = [...details.querySelectorAll(".pkg-rules > div")];
    expect(rows[0].querySelector("dd")?.textContent).toBe("Bars");
    expect(rows.slice(1).map(row => [row.querySelector("dt")?.textContent, row.querySelector("dd")?.textContent]))
      .toEqual(groups.contributes[0].rules.groups.map(g => [g.id, g.kinds.join(", ")]));
  };
  check("dialog .pkg-details");
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(activePackages()).toEqual([]);
  expect(mutations).toEqual([{ action: "install", id: groups.id, revision: 1, digest: grouped.digest, text: input }]);
  check(".pkg-installed .pkg-details");
  button("Enable").click();
  await vi.waitFor(() => expect(activePackages()).toEqual([groups]));
  const diagnostics = host.querySelector<HTMLDetailsElement>(".pkg-diagnostics")!;
  diagnostics.open = true;
  diagnostics.dispatchEvent(new Event("toggle"));
  expect(diagnostics.textContent).toContain("Side panel cards enabled by packages (1)");
  expect(host.querySelector(".ipkg-snapshot")).toBeNull();
  expect([...new Set(ipc.invoke.mock.calls.map(([name]) => name))]).toEqual([
    "extension_packages_list", "extension_package_preview", "extension_package_change",
  ]);
});

it("explains the tool rate and warns before installing a newer display format", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  write(JSON.stringify(outcomes));
  ipc.invoke.mockResolvedValueOnce({ manifest: outcomes, digest: grouped.digest });
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("dialog .pkg-rules dd")?.textContent).toBe("Tool failure rate"));
  expect(host.querySelector(".pkg-version-warning")?.textContent).toContain("side panel API 1.3");
  expect(host.querySelector(".pkg-details")?.textContent).toContain("excludes starts and other events");
  expect(mutations).toEqual([]);
});

it("shows counts and bars separately for two packages that share the groups position", async () => {
  const alternate = {
    ...groups, id: "studio.counts", contributes: groups.contributes.map(c => ({ ...c, rules: { ...c.rules, display: "counts" } })),
  } as PackageManifest;
  await mount([{ ...installed, ...grouped, enabled: true }, { ...installed, manifest: alternate, enabled: true }]);
  expect([...host.querySelectorAll(".pkg-rules > div:first-child dd")].map(el => el.textContent)).toEqual(["Bars", "Counts"]);
  const diagnostics = host.querySelector<HTMLDetailsElement>(".pkg-diagnostics")!;
  diagnostics.open = true;
  diagnostics.dispatchEvent(new Event("toggle"));
  expect(diagnostics.textContent).toContain("2 of 2 packages enabled");
  expect(diagnostics.textContent).toContain("Side panel cards enabled by packages (1)");
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke).toHaveBeenCalledOnce();
});

it("edits only verified groups, cancels back to review and requires a fresh preview for changed JSON", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  button("Groups example").click();
  const original = host.querySelector("textarea")!.value;
  expect(button("Edit groups…")).toBeUndefined();
  button("Review package").click();
  await vi.waitFor(() => expect(button("Edit groups…")).toBeTruthy());
  button("Edit groups…").click();
  expect(host.querySelector("#pkg-title")?.textContent).toBe("Edit groups");
  expect(document.activeElement).toBe(host.querySelector("#pkg-title"));
  expect(button("Install")).toBeUndefined();
  expect(button("Review package")).toBeUndefined();
  expect(host.querySelector("dialog .pkg-details")).toBeNull();
  const kind = () => host.querySelector<HTMLButtonElement>('dialog button[aria-label="AgentMessage"]')!;
  expect(kind().getAttribute("aria-pressed")).toBe("true");
  kind().click();
  host.querySelector("dialog")!.dispatchEvent(new Event("cancel", { cancelable: true }));
  expect(button("Install")).toBeTruthy();
  expect(document.activeElement).toBe(host.querySelector("#pkg-title"));
  button("Edit groups…").click();
  expect(kind().getAttribute("aria-pressed")).toBe("true");
  kind().click();
  button("Use JSON").click();
  const input = host.querySelector("textarea")!;
  expect(document.activeElement).toBe(input);
  const edited = input.value;
  expect(JSON.parse(edited).contributes[0].rules.groups[0].kinds).toEqual(["UserPromptSubmit"]);
  expect(button("Install")).toBeUndefined();
  expect(button("Edit groups…")).toBeUndefined();
  button("Review package").click();
  await vi.waitFor(() => expect(button("Install")).toBeTruthy());
  expect(host.querySelector("dialog .pkg-rules")?.textContent).not.toContain("AgentMessage");
  expect(ipc.invoke.mock.calls.filter(([name]) => name === "extension_package_preview").map(([, p]) => p.text))
    .toEqual([original, edited]);
  expect(mutations).toEqual([]);
  button("Install").click();
  await vi.waitFor(() => expect(button("Enable")).toBeTruthy());
  expect(mutations).toEqual([{ action: "install", id: groups.id, revision: 1, digest: editedDigest, text: edited }]);
  expect(activePackages()).toEqual([]);
});

it("edits an installed copy, pins its identity and version and requires an explicit reviewed update", async () => {
  const { mutations } = await mount([{ ...installed, ...grouped, enabled: true }]);
  const edit = button("Edit groups…");
  edit.click();
  button("Cancel").click();
  expect(host.querySelector("dialog")).toBeNull();
  expect(document.activeElement).toBe(edit);
  edit.click();
  expect(button("Update")).toBeUndefined();
  button("Counts").click();
  button("Use JSON").click();
  expect(button("Load example")).toBeUndefined();
  expect(button("Choose file…")).toBeUndefined();
  expect(host.querySelector("dialog")?.textContent).toContain("Replacing installed version 0.1.0");
  const value = host.querySelector("textarea")!.value;
  expect(JSON.parse(value)).toMatchObject({ id: groups.id, version: "0.1.1", contributes: [{ rules: { display: "counts" } }] });
  expect(button("Update")).toBeUndefined();
  expect(activePackages()).toEqual([groups]);
  expect(ipc.invoke).toHaveBeenCalledOnce();
  write(JSON.stringify(sample));
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("dialog [role=alert]")?.textContent).toContain("Keep the installed package ID"));
  expect(button("Install")).toBeUndefined();
  expect(button("Update")).toBeUndefined();
  write(value);
  button("Review package").click();
  await vi.waitFor(() => expect(button("Update")).toBeTruthy());
  expect(host.querySelector("dialog")?.textContent).toContain("Replacing installed version 0.1.0");
  expect(host.querySelector("dialog .pkg-rules dd")?.textContent).toBe("Counts");
  expect(mutations).toEqual([]);
  button("Update").click();
  await vi.waitFor(() => expect(button("Roll back…")).toBeTruthy());
  expect(activePackages()).toEqual([]);
  expect(mutations).toEqual([{ action: "update", current: grouped.digest, id: groups.id,
    revision: 1, digest: editedDigest, text: value }]);
  for (const action of ["Roll back…", "Remove…"]) {
    button(action).click();
    expect(host.querySelector("dialog")?.textContent).not.toContain("Edit groups…");
    button("Cancel").click();
  }
});

it("preserves the draft text but blocks a stale installed edit and avoids patch version overflow", async () => {
  const manifest = { ...grouped.manifest, version: "1.0.4294967295" };
  const { mutations, externalChange } = await mount([{ ...installed, ...grouped, manifest }]);
  button("Edit groups…").click();
  externalChange();
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(2));
  button("Use JSON").click();
  expect(JSON.parse(host.querySelector("textarea")!.value)).toEqual(manifest);
  expect(button("Review package").disabled).toBe(true);
  expect(host.querySelector("dialog [role=alert]")?.textContent).toContain("installed packages changed");
  expect(mutations).toEqual([]);
});

it("offers one explicit Plan & agents link for both cards and invalidates it across revisions", async () => {
  const old = page();
  const navigate = vi.spyOn(sidePanel, "openInspector").mockImplementation(() => {});
  const notice = () => bus.notices().find(n => n.key === "extension-package-change");
  try {
    setPage("settings");
    await setSetting("client/extensionPackageNotices", true, { persist: false });
    await mount([{ ...installed, ...cards }], true);
    const input = host.querySelector<HTMLInputElement>(".extension-tools input")!;
    input.value = "Subagent activity";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect(host.querySelector(".pkg-installed")?.textContent).toContain(inspector.id);
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.actions?.map(action => action.label)).toEqual(["Plan & agents"]));
    const stale = notice()!.actions![0];
    expect(navigate).not.toHaveBeenCalled();
    expect(page()).toBe("settings");
    button("Disable").click();
    await vi.waitFor(() => expect(notice()?.text).toBe("Package disabled."));
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.actions).toHaveLength(1));
    expect(stale.disabled!()).toBe(true);
    await stale.run();
    expect(navigate).not.toHaveBeenCalled();
    expect(page()).toBe("settings");
    await notice()!.actions![0].run();
    expect(navigate).toHaveBeenCalledExactlyOnceWith("plan");
    expect(page()).toBe("sessions");
    expect(notice()).toBeUndefined();
  } finally { setPage(old); }
});

it("offers only current navigation targets, replaces notices and honors the device switch", async () => {
  const old = page();
  const notice = () => bus.notices().find(n => n.key === "extension-package-change");
  try {
    setPage("settings");
    await setSetting("client/extensionPackageNotices", true, { persist: false });
    await mount([installed]);
    expect(notice()).toBeUndefined();
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.text).toBe("Package enabled."));
    const open = notice()!.actions![0];
    expect(open.label).toBe("Overview");
    expect(open.disabled!()).toBe(false);
    button("Disable").click();
    await vi.waitFor(() => expect(notice()?.text).toBe("Package disabled."));
    expect(open.disabled!()).toBe(true);
    await open.run();
    expect(page()).toBe("settings");
    expect(bus.notices().filter(n => n.key === "extension-package-change")).toHaveLength(1);
    button("Enable").click();
    await vi.waitFor(() => expect(notice()?.actions?.length).toBe(1));
    await open.run();
    expect(page()).toBe("settings");
    await notice()!.actions![0].run();
    expect(page()).toBe("dashboard");
    expect(notice()).toBeUndefined();
    await setSetting("client/extensionPackageNotices", false, { persist: false });
    button("Disable").click();
    await vi.waitFor(() => expect(activePackages()).toEqual([]));
    expect(notice()).toBeUndefined();
  } finally { setPage(old); }
});

it("finds a verified package by its catalog name and focuses its disclosure before any action", async () => {
  const entry = extensionCatalog.find((item): item is CatalogPackage => item.kind === "package" && item.id === sample.id)!;
  const { mutations } = await mount([{ ...installed, digest: entry.reference.digest }], true);
  const input = host.querySelector<HTMLInputElement>(".extension-tools input")!;
  input.value = entry.title;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  const disclosure = host.querySelector<HTMLButtonElement>(".pkg-installed .extension-disclosure")!;
  expect(document.activeElement).toBe(disclosure);
  expect(disclosure.getAttribute("aria-expanded")).toBe("false");
  disclosure.click();
  expect(host.querySelector<HTMLElement>(".pkg-installed .extension-panel")!.hidden).toBe(false);
  expect(mutations).toEqual([]);
  expect(ipc.invoke).toHaveBeenCalledOnce();
});

it("filters packages and native adapters without re-reading, re-subscribing or confusing their IDs", async () => {
  const local = { ...installed, manifest: { ...installed.manifest, id: "provider.codex" } };
  await mount([local, { ...installed, enabled: true, manifest: mixed as PackageManifest }], true);
  const input = host.querySelector<HTMLInputElement>(".extension-tools input")!;
  const select = (filter: string) => host.querySelector<HTMLButtonElement>(`[data-filter="${filter}"]`)!.click();
  input.value = "provider.codex";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  expect(host.querySelectorAll(".adapter-row")).toHaveLength(1);
  expect(host.querySelectorAll(".pkg-installed")).toHaveLength(1);
  const controls = [...host.querySelectorAll(".extension-disclosure")].map(node => node.getAttribute("aria-controls"));
  expect(controls).toHaveLength(2);
  expect(new Set(controls).size).toBe(2);
  expect(host.querySelectorAll('[data-setting="provider.codex"]')).toHaveLength(1);
  select("providers");
  expect(host.querySelector(".pkg-installed")).toBeNull();
  host.querySelector<HTMLButtonElement>(".adapter-toggle")!.click();
  expect(host.querySelector(".adapter-info")?.textContent).toContain("Launch options");
  select("disabled");
  expect(host.querySelector(".adapter-row")).toBeNull();
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("provider.codex");
  select("features");
  select("packages");
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke).toHaveBeenCalledOnce();
  expect(ipc.invoke.mock.calls[0][0]).toBe("extension_packages_list");
  expect(packages.diagnostics().viewers).toBe(1);
});

it("shows the ordered permissions derived by native preview and never echoes arbitrary error fields", async () => {
  const { mutations } = await mount();
  button("Import JSON…").click();
  write("invalid");
  const permissions = ["activity.groups.render/1", "sessions.view.render/1"];
  ipc.invoke.mockRejectedValueOnce({ permissions });
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("[role=alert]")?.textContent).toContain(JSON.stringify(permissions)));
  write("invalid");
  ipc.invoke.mockRejectedValueOnce({ permissions: ["private source text"] });
  button("Review package").click();
  await vi.waitFor(() => expect(host.querySelector("[role=alert]")?.textContent).toContain("Could not verify"));
  expect(host.textContent).not.toContain("private source text");
  expect(mutations).toEqual([]);
});

it("recovers team handoffs by original request and pages history even after all packages were removed", async () => {
  const { mutations } = await mount([], true);
  const requestId = "10000000-1111-4444-aaaa-000000000001";
  const item = {
    requestId, status: "unknown", title: "Verify routing",
    source: { id: "local.studio", packageRevision: 7, revision: 3, digest: "a".repeat(64), epoch: "b".repeat(64),
      task: "check", memberId: "20000000-1111-4444-aaaa-000000000002", attempt: 1, stage: 1, round: 1,
      team: "30000000-1111-4444-aaaa-000000000003", project: "example-project" },
  };
  const port = vi.fn().mockResolvedValueOnce({ items: [item], next: 7 })
    .mockResolvedValueOnce({ ...item, status: "refused" })
    .mockResolvedValueOnce({ items: [], next: 7 })
    .mockResolvedValueOnce({ items: [] });
  const original = ipc.invoke.getMockImplementation()!;
  ipc.invoke.mockImplementation((name, args) => name === "extension_team_handoff" ? port(args.request) : original(name, args));
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  expect(port).not.toHaveBeenCalled();
  host.querySelector<HTMLButtonElement>('[role=option][data-value="handoffs"]')!.click();
  await vi.waitFor(() => expect(host.textContent).toContain(item.title));
  expect(host.querySelector(".th-history")?.textContent).toContain("Delivery unconfirmed.");
  button("Check result").click();
  await vi.waitFor(() => expect(host.textContent).toContain("No task was created."));
  expect(button("Open in Tasks")).toBeUndefined();
  button("Older").click();
  await vi.waitFor(() => expect(host.textContent).toContain("Could not read team handoffs."));
  button("Latest").click();
  await vi.waitFor(() => expect(host.textContent).toContain("No team handoffs yet."));
  button("Back to My extensions").click();
  expect(host.querySelector(".th-history")).toBeNull();
  expect(port.mock.calls).toEqual([[{ op: "history" }], [{ op: "check", requestId }], [{ op: "history", before: 7 }], [{ op: "history" }]]);
  expect(mutations).toEqual([]);
});
