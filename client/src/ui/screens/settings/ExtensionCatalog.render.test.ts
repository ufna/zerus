// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import { extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { packages, type InstalledPackage, type PackageChange, type PackageSnapshot } from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { settingsReady } from "../../../store/settings";
import { ExtensionsSection } from "./Extensions";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), unsubscribe: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: ipc.listen }));
const host = document.createElement("div");
let dispose: () => void;
const entry = (id: string) => extensionCatalog.find((e): e is CatalogPackage => e.kind === "package" && e.id === id)!;
const preview = (id: string) => ({ manifest: entry(id).manifest, digest: entry(id).reference.digest });
const installed = (id: string): InstalledPackage => ({ ...preview(id), enabled: false, previous: null, source: "local" });
const filter = (key: string) => host.querySelector<HTMLButtonElement>('[data-filter="' + key + '"]')!;
const count = (key: string) => Number(filter(key).querySelector("span")!.textContent);
const card = (id: string) => host.querySelector<HTMLElement>('[data-setting="catalog-' + id + '"]')!;
const dialog = () => document.querySelector<HTMLDialogElement>("dialog[open]")!;
const search = () => host.querySelector<HTMLInputElement>(".extension-tools input")!;
function type(value: string) {
  search().value = value;
  search().dispatchEvent(new Event("input", { bubbles: true }));
}
function click(root: Element, label: string) {
  const button = [...root.querySelectorAll("button")].find(b => b.textContent === label);
  if (!button || button.disabled) throw new Error("Missing action " + label);
  button.click();
}

async function mount(initial: InstalledPackage[] = []) {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  let snapshot: PackageSnapshot = { packages: initial, revision: 1 };
  const writes: PackageChange[] = [];
  ipc.listen.mockResolvedValue(ipc.unsubscribe);
  ipc.invoke.mockImplementation(async (name, payload) => {
    if (name === "extension_packages_list") return snapshot;
    if (name === "extension_package_preview") return preview(JSON.parse(payload.text).id);
    if (name !== "extension_package_change") throw new Error(name);
    const change: PackageChange = payload.change;
    writes.push(change);
    snapshot = { packages: [{ ...installed(change.id), enabled: change.action === "enable" }], revision: snapshot.revision + 1 };
    return snapshot;
  });
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionsSection, {}), host);
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  return writes;
}

afterEach(() => {
  dispose?.();
  bus.clearNotice("extension-package-change");
  host.remove();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("keeps discovery out of installed counts and browses without any extra reads", async () => {
  await mount();
  expect(count("all")).toBe(28);
  expect(count("packages")).toBe(0);
  expect(count("catalog")).toBe(6);
  type("studio.fleet-review");
  expect(count("all")).toBe(0);
  expect(host.querySelector(".catalog-empty")).toBeNull();
  host.querySelector<HTMLButtonElement>(".ec-discover")!.click();
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(1);
  search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(document.activeElement).toBe(card("studio.fleet-review").querySelector("summary"));
  type("session.progress.render/1");
  expect(count("catalog")).toBe(2);
  expect(card("studio-kit")).toBeTruthy();
  expect(card("studio.inspector").textContent).toContain("Show plan progress");
  expect(card("studio.inspector").textContent).toContain(entry("studio.inspector").reference.digest);
  type("missing-in-catalog");
  click(host, "Clear filters");
  expect(filter("catalog").getAttribute("aria-pressed")).toBe("true");
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(6);
  filter("providers").click();
  filter("catalog").click();
  expect(packages.diagnostics().viewers).toBe(1);
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list"]);
  dispose();
  expect(ipc.unsubscribe).toHaveBeenCalledOnce();
});

it("keeps a full package ID together while still finding its kit and supporting capability searches", async () => {
  const id = "studio.inspector";
  await mount([installed("studio.groups"), installed("studio.activity"), installed(id)]);
  filter("catalog").click();
  type(" STUDIO.INSPECTOR ");
  expect(count("catalog")).toBe(2);
  expect(card(id)).toBeTruthy();
  expect(card("studio-kit")).toBeTruthy();
  type("session.inspector/1");
  expect(count("catalog")).toBe(4);
  type("studio activity");
  expect(count("catalog")).toBeGreaterThan(1);
  type("studio.activity");
  expect(count("catalog")).toBe(1);
  expect(count("packages")).toBe(1);
  click(card("studio.activity"), "Manage");
  expect(host.querySelectorAll(".pkg-installed")).toHaveLength(1);
  expect(host.querySelector(".pkg-installed")?.getAttribute("data-package-id")).toBe("studio.activity");
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list"]);
});

it("recognizes installed IDs outside the catalog without taking over partial searches", async () => {
  const custom = structuredClone(installed("studio.groups"));
  custom.manifest.id = "studio.act";
  await mount([custom, installed("studio.activity")]);
  type("studio.ac");
  expect(count("packages")).toBe(2);
  type(custom.manifest.id);
  expect(count("packages")).toBe(1);
  expect(count("catalog")).toBe(0);
  expect(host.querySelector(".pkg-installed")?.getAttribute("data-package-id")).toBe(custom.manifest.id);
});

it("checks both kit files only on request and returns to the filtered catalog on Back", async () => {
  const writes = await mount();
  filter("catalog").click();
  type("studio kit");
  click(card("studio-kit"), "Review kit…");
  await vi.waitFor(() => expect(dialog()?.querySelector("h2")?.textContent).toBe("Review extension kit"));
  expect(dialog().querySelectorAll(".pp-row")).toHaveLength(2);
  expect(dialog().querySelector("textarea")).toBeNull();
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual([
    "extension_packages_list", "extension_package_preview", "extension_package_preview",
  ]);
  click(dialog(), "Back");
  expect(dialog()).toBeNull();
  expect(search().value).toBe("studio kit");
  expect(writes).toEqual([]);
});

it("installs a verified package disabled, updates live counts and takes Manage to the installed copy", async () => {
  const writes = await mount();
  filter("catalog").click();
  const id = "studio.inspector";
  click(card(id), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Install"));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(card(id).textContent).toContain("Installed, disabled"));
  expect(count("packages")).toBe(1);
  expect(count("all")).toBe(29);
  expect(count("catalog")).toBe(6);
  click(card(id), "Review and enable…");
  expect(writes).toHaveLength(1);
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(card("studio-kit").textContent).toContain("1 of 2 ready"));
  expect(writes.map(w => w.action)).toEqual(["install", "enable"]);
  click(card(id), "Manage");
  await vi.waitFor(() => expect(document.activeElement?.closest(".pkg-installed")?.getAttribute("data-package-id")).toBe(id));
  expect(search().value).toBe(id);
  expect(filter("packages").getAttribute("aria-pressed")).toBe("true");
  expect(ipc.listen).toHaveBeenCalledOnce();
});

it("routes personal files through the existing importers and prevents a late kit from covering them", async () => {
  const writes = await mount();
  filter("catalog").click();
  let resolve!: (p: ReturnType<typeof preview>) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  click(card("studio-kit"), "Review kit…");
  click(host, "Import profile or kit…");
  expect(dialog().querySelector("textarea")).toBe(document.activeElement);
  resolve(preview("studio.groups"));
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledTimes(3));
  expect(document.querySelectorAll("dialog[open]")).toHaveLength(1);
  click(dialog(), "Back");
  expect(dialog()).toBeNull();
  click(host, "Import package…");
  click(dialog(), "Load example");
  click(dialog(), "Review package");
  await vi.waitFor(() => expect(dialog().textContent).toContain("Install"));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(search().value).toBe("studio.fleet-review"));
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("Disabled");
  expect(writes.map(w => w.action)).toEqual(["install"]);
});
