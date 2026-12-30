// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import { extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { MAX_INSTALLED_PACKAGES, packages, type InstalledPackage } from "../../../extensions/packages";
import * as i18n from "../../../i18n";
import ru from "../../../i18n.ru.json";
import { settingsReady } from "../../../store/settings";
import { ExtensionsSection } from "./Extensions";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), providers: vi.fn().mockResolvedValue({ available: true, providers: [] }) }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: (cmd: string, ...args: unknown[]) =>
  cmd === "local_provider" ? ipc.providers(...args) : ipc.invoke(cmd, ...args) }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: async () => () => {} }));

const host = document.createElement("section");
const item = extensionCatalog.find((e): e is CatalogPackage => e.id === "studio.inspector" && e.kind === "package")!;
const installed = { source: "local", manifest: item.manifest, digest: item.reference.digest, enabled: true, previous: null } as const;
let dispose: () => void;

function click(label: string) {
  const button = [...host.querySelectorAll("button")].find(b => b.textContent === label);
  expect(button, label).toBeTruthy();
  button!.click();
}

function search(value: string) {
  const input = host.querySelector<HTMLInputElement>(".extension-tools input")!;
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function move(facet: string, key = "ArrowDown") {
  host.querySelector<HTMLElement>('[data-facet="' + facet + '"]')!.dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true }));
}

async function mount(initial: InstalledPackage[] = []) {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  ipc.invoke.mockResolvedValue({ packages: initial, revision: 1 });
  const [reveal, next] = createSignal<{ anchor?: string }>();
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionsSection, { get reveal() { return reveal(); } }), host);
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  expect(ipc.providers).toHaveBeenCalledExactlyOnceWith({ request: { op: "list" } });
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  host.querySelector<HTMLButtonElement>('[role=option][data-value="developer"]')!.click();
  return next;
}

afterEach(() => {
  dispose?.();
  host.remove();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("finds English and localized tasks across a kit and its member without loading any manifests", async () => {
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(ru, "ru", source, ...args));
  await mount();
  for (const term of ["show subagent activity", "Показывать активность субагентов"]) {
    search(term);
    expect(host.querySelectorAll(".ec-card")).toHaveLength(3);
    expect(host.querySelector('[data-setting="catalog-studio.inspector"]')).toBeTruthy();
    expect(host.querySelector('[data-setting="catalog-studio-kit"]')).toBeTruthy();
  }
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
});

it("combines type and installation status, clears empty results and respects sidebar navigation", async () => {
  const reveal = await mount([installed]);
  click("Filters");
  move("type");
  move("availability");
  move("availability");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  expect(host.querySelector(".ec-card")?.getAttribute("data-setting")).toBe("catalog-studio.inspector");
  move("type");
  expect(host.querySelector(".ec-no-results")).toBeTruthy();
  expect(host.querySelector(".ec-card")).toBeNull();
  click("Clear filters");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(extensionCatalog.length);
  move("type");
  move("type");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  reveal({ anchor: "catalog-studio.groups" });
  expect(host.querySelectorAll(".ec-card")).toHaveLength(extensionCatalog.length - 1);
  move("type");
  search("nothing matches here");
  click("Clear filters");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(extensionCatalog.length - 1);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
});

it("compares visible offers without actions, hides stale results and drops the open publisher on close", async () => {
  await mount();
  const offer = { manifest: { ...installed.manifest, id: "orbit.plan" }, digest: "ab".repeat(32) };
  const skipped = { id: "orbit.next", version: "1.1.0", digest: "cd".repeat(32), slot: "session.inspector/1",
    required: 2, supported: 1 };
  const file = { schema: 1, kind: "zerus-extension-catalog", namespace: "orbit", packages: [offer], withdrawn: [],
    unavailable: [skipped] };
  ipc.invoke.mockResolvedValueOnce(file);
  click("Paste catalog JSON…");
  const input = host.querySelector<HTMLTextAreaElement>(".ec-picker textarea")!;
  input.value = JSON.stringify(file);
  input.dispatchEvent(new Event("input", { bubbles: true }));
  click("Review catalog");
  await vi.waitFor(() => expect(host.querySelector(".ec-file")).toBeTruthy());
  click("Compare");
  const comparison = () => host.querySelector(".ec-comparison");
  expect(comparison()?.textContent).toContain("Publisher unverified");
  expect(comparison()?.textContent).toContain("Show plan progress");
  expect(comparison()?.textContent).toContain("requires API 1.2");
  expect(comparison()?.querySelectorAll('button:not([role="combobox"])')).toHaveLength(0);
  comparison()?.querySelector("button")?.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
  expect(comparison()?.textContent).toContain("studio.groups");
  click("Filters");
  move("publisher", "End");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(2);
  expect(comparison()?.textContent).not.toContain("studio.groups");
  move("compatibility", "End");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  expect(host.querySelector(".ec-card")?.getAttribute("data-incompatible-package")).toBe("orbit.next");
  expect(comparison()).toBeNull();
  click("Close catalog");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(extensionCatalog.length);
  expect(host.textContent).not.toContain("orbit.next");
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list", "extension_catalog_preview"]);
});

it("explains a full inventory and limits its install filter without suppressing updates", async () => {
  const prior = { ...installed, manifest: { ...installed.manifest, version: "0.0.1" }, digest: "ef".repeat(32) };
  await mount([prior, ...Array.from({ length: MAX_INSTALLED_PACKAGES - 1 }, (_, index) => ({
    ...installed, manifest: { ...installed.manifest, id: "local.other" + index },
  }))]);
  const kit = host.querySelector('[data-setting="catalog-studio-kit"]')!;
  expect(kit.textContent).toContain("bring the total to 17");
  const offer = host.querySelector('[data-setting="catalog-studio.groups"]')!;
  expect(offer.textContent).toContain("All 16 package slots are in use");
  expect(offer.textContent).not.toContain("Review installation");
  const update = host.querySelector('[data-setting="catalog-studio.inspector"]')!;
  expect(update.textContent).toContain("Review update");
  expect(update.textContent).not.toContain("slots are in use");
  click("Filters");
  move("availability");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(0);
  move("availability");
  move("availability");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  expect(host.querySelector(".ec-card")?.getAttribute("data-setting")).toBe("catalog-studio.inspector");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
});
