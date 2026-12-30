// @vitest-environment happy-dom
import { createComponent, createRoot, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import { setExtensionsPaused } from "../../../extensions/diagnostics";
import { providerInventory, type InstalledProvider } from "../../../extensions/localProviders";
import { providerAdapters } from "../../../extensions/providerAdapters";
import { localProviders, providerWorkspace, publishInstalledProviders } from "../../../extensions/providerWorkspace";
import { settingsReady } from "../../../store/settings";
import { detailTab, page, setDetailTab, setPage } from "../../../store/ui";
import { ProviderPage } from "../../providers/ProviderScreen";
import { ExtensionsSection } from "./Extensions";
import { settingsIndex } from "./search";
import { SECTIONS } from "./sections";

const ipc = vi.hoisted(() => ({ registry: vi.fn(), views: vi.fn() }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: async () => () => {} }));
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<object>(), invoke: (name: string, args: unknown) => {
    if (name === "extension_packages_list") return Promise.resolve({ revision: 1, packages: [] });
    if (name === "cancel_content_search") return Promise.resolve();
    if (name === "local_provider") return ipc.registry(args);
    if (name === "provider_views") return ipc.views(args);
    throw new Error(name);
  },
}));

const first = { id: "org.counter", name: "<b>Counter</b>", digest: "a".repeat(64), generation: "1".repeat(32), enabled: false };
const active = { ...first, enabled: true, generation: "2".repeat(32) };
const second = { id: "studio.notes", name: "Notes", digest: "b".repeat(64), generation: "3".repeat(32), enabled: true };
const inventory = (...providers: InstalledProvider[]) => ({ available: true, providers });
const pin = (op: string, item: InstalledProvider) => ({ op, id: item.id, generation: item.generation });
const requests = () => ipc.registry.mock.calls.map(([args]) => args);
const settle = async () => { for (let i = 0; i < 10; ++i) await Promise.resolve(); };
const filter = (name: string) => document.querySelector<HTMLButtonElement>(`[data-filter="${name}"]`)!;
const count = (name: string) => Number(filter(name).querySelector("span")!.textContent);
const group = () => document.querySelector<HTMLElement>('[data-setting="local-providers"]')!;
const card = (item: InstalledProvider) => document.querySelector<HTMLElement>(`[data-provider-id="${item.id}"]`)!;
const action = (root: HTMLElement, label: string) => [...root.querySelectorAll("button")].find(b => b.textContent === label)!;
const expand = (item: InstalledProvider) => card(item).querySelector<HTMLButtonElement>(".extension-disclosure")!.click();
const add = () => action(group(), "Add provider…");
const refresh = () => group().querySelector<HTMLButtonElement>('[aria-label="Refresh local providers"]')!.click();
const search = (value: string) => {
  const field = document.querySelector<HTMLInputElement>(".extension-tools input")!;
  field.value = value;
  field.dispatchEvent(new Event("input", { bubbles: true }));
};
const cleanup: (() => void)[] = [];
function mount(component: Component) {
  const root = document.body.appendChild(document.createElement("section"));
  cleanup.push(render(() => createComponent(component, {}), root));
  return root;
}

beforeEach(async () => {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
});
afterEach(async () => {
  for (const stop of cleanup.splice(0)) stop();
  await settle();
  document.body.replaceChildren();
  setExtensionsPaused(false);
  publishInstalledProviders([]);
  setPage("sessions");
  setDetailTab("activity");
  vi.restoreAllMocks();
  vi.resetAllMocks();
});

it("keeps startup passive and never resurrects a disabled provider from a late discovery", async () => {
  let release!: () => void;
  ipc.views.mockReturnValueOnce(new Promise(resolve => { release = () => resolve({ providers: [first.id] }); }));
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  expect(ipc.registry).not.toHaveBeenCalled();
  expect(ipc.views).toHaveBeenCalledExactlyOnceWith({ request: { op: "list" } });
  ipc.registry.mockResolvedValue(inventory(first));
  mount(ExtensionsSection);
  await settle();
  release();
  await settle();
  expect(localProviders()).toEqual([]);
  expect(ipc.views).toHaveBeenCalledOnce();
});

it("installs disabled, handles native cancellations and opens the exact enabled provider without sending file data", async () => {
  const disabled = { ...first, generation: "4".repeat(32) };
  ipc.registry.mockResolvedValueOnce(inventory(second)).mockResolvedValueOnce(inventory(second))
    .mockResolvedValueOnce(inventory(second, first)).mockResolvedValueOnce(inventory(second, first))
    .mockResolvedValueOnce(inventory(second, active)).mockResolvedValueOnce(inventory(second, disabled))
    .mockResolvedValueOnce(inventory(second, disabled)).mockResolvedValueOnce(inventory(second));
  mount(ExtensionsSection);
  await settle();
  expect(add().disabled).toBe(false);
  expect(count("providers")).toBe(providerAdapters.length + 1);
  const all = count("all"), off = count("disabled");
  filter("providers").click();
  add().click();
  expect(add().disabled).toBe(true);
  add().click();
  await settle();
  expect(card(first)).toBeNull();
  add().click();
  await settle();
  expect(card(first).querySelector(".extension-title")?.textContent).toBe(first.name);
  expect(card(first).querySelector("b")).toBeNull();
  expect(card(first).textContent).toContain(first.digest);
  expect(card(first).textContent).toContain("Disabling keeps");
  expect(count("all")).toBe(all + 1);
  expect(count("disabled")).toBe(off + 1);
  expect(localProviders()).toEqual([second.id]);
  action(card(first), "Enable…").click();
  await settle();
  expect(card(first).querySelector(".extension-status")?.textContent).toBe("Disabled");
  const old = action(card(first), "Enable…");
  old.click();
  await settle();
  document.body.append(old);
  old.click();
  expect(document.querySelector("dialog")).toBeNull();
  expect(count("disabled")).toBe(off);
  expect(localProviders()).toEqual([second.id, first.id]);
  expect(ipc.views).not.toHaveBeenCalled();
  action(card(active), "Open").click();
  expect(page()).toBe("providers");
  mount(ProviderPage);
  await settle();
  expect(ipc.views).toHaveBeenCalledExactlyOnceWith({ request: {
    op: "view", provider: first.id, surface: "page", selection: null,
  } });
  action(card(active), "Disable").click();
  await settle();
  expect(localProviders()).toEqual([second.id]);
  expect(ipc.views).toHaveBeenLastCalledWith({ request: {
    op: "view", provider: second.id, surface: "page", selection: null,
  } });
  expand(disabled);
  action(card(disabled), "Remove…").click();
  await settle();
  expect(card(disabled)).toBeTruthy();
  action(card(disabled), "Remove…").click();
  await settle();
  expect(card(disabled)).toBeNull();
  expect(count("all")).toBe(all);
  expect(requests()).toEqual([
    { op: "list" }, { op: "add" }, { op: "add" }, pin("enable", first), pin("enable", first),
    pin("disable", active), pin("remove", disabled), pin("remove", disabled),
  ].map(request => ({ request })));
});

it("indexes installed IDs separately from agent adapters and keeps search, filters and disclosures passive", async () => {
  const conflict = { ...first, id: "provider.codex" };
  ipc.registry.mockResolvedValue(inventory(conflict, second));
  const host = mount(ExtensionsSection);
  await settle();
  expect(settingsIndex(SECTIONS, s => s)("Python")[0].anchor).toBe("local-providers");
  search(conflict.id);
  expect(count("all")).toBe(2);
  expect(count("providers")).toBe(2);
  expect(host.querySelectorAll('[data-setting="provider.codex"]')).toHaveLength(1);
  expect(card(conflict).hasAttribute("data-setting")).toBe(false);
  expand(conflict);
  expect(host.querySelector('[data-setting="provider.codex"] .extension-panel')?.hasAttribute("hidden")).toBe(true);
  search("Python counter");
  expect(count("all")).toBe(1);
  expect(count("disabled")).toBe(1);
  expect(count("packages")).toBe(0);
  search("provider.view/1");
  filter("disabled").click();
  expect(count("providers")).toBe(2);
  expect(card(second)).toBeNull();
  expect(card(conflict)).toBeTruthy();
  filter("packages").click();
  expect(group()).toBeNull();
  filter("providers").click();
  search("nothing-like-that");
  expect(group()).toBeNull();
  expect(host.querySelector(".catalog-empty")).toBeTruthy();
  expect(requests()).toEqual([{ request: { op: "list" } }]);
  expect(ipc.views).not.toHaveBeenCalled();
});

it("pauses surfaces and enable actions while retaining choices and allowing revocation", async () => {
  ipc.registry.mockResolvedValueOnce(inventory(first, second)).mockResolvedValueOnce(inventory(first, { ...second, enabled: false }));
  mount(ExtensionsSection);
  await settle();
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  setDetailTab("providers");
  setPage("providers");
  const before = count("disabled");
  setExtensionsPaused(true);
  expect(page()).toBe("sessions");
  expect(detailTab()).toBe("activity");
  expect(localProviders()).toEqual([]);
  expect(card(second).textContent).toContain("Paused for diagnostics");
  expect(count("disabled")).toBe(before);
  expect(action(card(first), "Enable…").disabled).toBe(true);
  action(card(second), "Disable").click();
  await settle();
  setExtensionsPaused(false);
  expect(localProviders()).toEqual([]);
  expect(count("disabled")).toBe(before + 1);
  expect(requests()).toEqual([{ request: { op: "list" } }, { request: pin("disable", second) }]);
  expect(ipc.views).not.toHaveBeenCalled();
});

it.each(["runtime", "platform"])("keeps disable and remove available without a usable %s", async reason => {
  const reply = { available: false, reason, providers: [first, second] };
  ipc.registry.mockResolvedValue(reply);
  mount(ExtensionsSection);
  await settle();
  expect(group().querySelector(".set-group-hint")?.textContent).toContain("Python");
  expect(localProviders()).toEqual([]);
  expect(add().disabled).toBe(true);
  expect(action(card(first), "Enable…").disabled).toBe(true);
  expect(action(card(second), "Disable").disabled).toBe(false);
  expand(first);
  expect(action(card(first), "Remove…").disabled).toBe(false);
  expect(action(card(second), "Open")).toBeUndefined();
  expect(ipc.views).not.toHaveBeenCalled();
});

it("rejects malformed or oversized inventories as a whole before creating controls", () => {
  expect(providerInventory(inventory(first, second))?.providers).toEqual([first, second]);
  for (const invalid of [null, {}, { available: 1, providers: [] }, { ...inventory(), reason: "runtime" },
    { ...inventory(), path: "hidden" }, { available: false, reason: "other", providers: [] },
    inventory(first, first), inventory(first, { ...second, generation: first.generation }),
    inventory(...[1, 2, 3, 4, 5].map(i => ({ ...first, id: "org.a" + i, generation: String(i).repeat(32) })))])
    expect(providerInventory(invalid)).toBeUndefined();
  for (const patch of [{ name: "" }, { name: "x".repeat(65) }, { name: "label\u202e" }, { id: "a.b.c" },
    { enabled: "yes" }, { generation: "A".repeat(32) }, { digest: "ab" }, { file: "private" }])
    expect(providerInventory(inventory(second, { ...first, ...patch } as InstalledProvider))).toBeUndefined();
});

it.each([
  ["invalid", "valid Zerus provider file"], ["duplicate", "already installed"], ["limit", "provider limit"],
  ["busy", "in progress"], ["store", "access the provider files"], ["unavailable", "unavailable on this computer"],
])("shows a fixed message for %s without repeating file selection", async (code, message) => {
  ipc.registry.mockResolvedValueOnce(inventory()).mockRejectedValueOnce(code);
  mount(ExtensionsSection);
  await settle();
  search("Add provider");
  expect(document.querySelector(".catalog-empty")).toBeNull();
  add().click();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain(message);
  expect(requests()).toEqual([{ request: { op: "list" } }, { request: { op: "add" } }]);
  expect(ipc.views).not.toHaveBeenCalled();
});

it("requires a fresh list after stale or unconfirmed changes without disclosing native errors or retrying", async () => {
  ipc.registry.mockResolvedValueOnce(inventory(first, second)).mockRejectedValueOnce("stale")
    .mockResolvedValueOnce(inventory(active, second)).mockRejectedValueOnce(new Error("/private/path"))
    .mockResolvedValueOnce({ ...inventory(first), unexpected: "private details" });
  mount(ExtensionsSection);
  await settle();
  search(first.id);
  action(card(first), "Enable…").click();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain("changed");
  expect(card(first)).toBeNull();
  expect(localProviders()).toEqual([second.id]);
  refresh();
  await settle();
  action(card(active), "Disable").click();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain("unconfirmed");
  expect(group().textContent).not.toContain("private");
  expect(localProviders()).toEqual([second.id]);
  refresh();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain("Could not load");
  expect(group().textContent).not.toContain("private");
  expect(card(first)).toBeNull();
  expect(add().disabled).toBe(true);
  expect(requests()).toEqual([
    { op: "list" }, pin("enable", first), { op: "list" }, pin("disable", active), { op: "list" },
  ].map(request => ({ request })));
});

it("recovers an interrupted native removal by listing once and never repeats the removal", async () => {
  const replacement = { ...first, generation: "5".repeat(32) };
  ipc.registry.mockResolvedValueOnce(inventory(second, active)).mockRejectedValueOnce("unknown")
    .mockResolvedValueOnce(inventory(second, replacement));
  ipc.views.mockResolvedValue({ token: "8".repeat(32), view: {
    title: "Notes", revision: 1, rows: [], actions: [{ id: "add", label: "Save", input: "Name" }],
  } });
  mount(ExtensionsSection);
  await settle();
  const view = mount(ProviderPage);
  await settle();
  const input = view.querySelector("input")!;
  input.value = "unsent";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  search(first.id);
  expand(active);
  const remove = action(card(active), "Remove…");
  remove.click();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain("Change unconfirmed");
  expect(add().disabled).toBe(true);
  expect(localProviders()).toEqual([second.id]);
  refresh();
  await settle();
  expect(group().querySelector("[role=alert]")).toBeNull();
  expect(action(card(replacement), "Enable…").disabled).toBe(false);
  expect(view.querySelector("input")).toBe(input);
  expect(input.value).toBe("unsent");
  document.body.append(remove);
  remove.click();
  expect(requests()).toEqual([{ request: { op: "list" } }, { request: pin("remove", active) }, { request: { op: "list" } }]);
  expect(ipc.views).toHaveBeenCalledOnce();
});

it("retires forms and unknown outcomes on replacement without disturbing a different provider", async () => {
  const replacement = { ...active, generation: "5".repeat(32) };
  const newer = { ...replacement, generation: "6".repeat(32) };
  ipc.registry.mockResolvedValueOnce(inventory(active, second)).mockResolvedValueOnce(inventory(replacement, second))
    .mockResolvedValueOnce(inventory(newer, second)).mockResolvedValueOnce(inventory(second));
  let finish!: () => void;
  const view = { title: "Test", revision: 1, rows: [], actions: [
    { id: "mark", label: "Mark" }, { id: "save", label: "Save", input: "Name" },
  ] };
  const read = { token: "1".repeat(32), view };
  ipc.views.mockResolvedValueOnce(read).mockRejectedValueOnce("unknown").mockResolvedValueOnce(read)
    .mockResolvedValueOnce(read).mockReturnValueOnce(new Promise(resolve => { finish = () => resolve({ status: "unknown" }); }))
    .mockResolvedValue(read);
  mount(ExtensionsSection);
  await settle();
  const host = mount(ProviderPage);
  await settle();
  action(host, "Mark").click();
  await settle();
  expect(action(host, "Check outcome")).toBeTruthy();
  action(host, second.name).click();
  await settle();
  const input = host.querySelector("input")!;
  input.value = "unsent";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  refresh();
  await settle();
  expect(host.querySelector("input")).toBe(input);
  expect(input.value).toBe("unsent");
  expect(ipc.views).toHaveBeenCalledTimes(3);
  action(host, active.name).click();
  await settle();
  expect(action(host, "Check outcome")).toBeUndefined();
  const retired = action(host, "Mark");
  retired.click();
  expect(retired.disabled).toBe(true);
  refresh();
  await settle();
  finish();
  document.body.append(retired);
  retired.click();
  await settle();
  expect(action(host, "Mark")).not.toBe(retired);
  expect(action(host, "Mark").disabled).toBe(false);
  expect(action(host, "Check outcome")).toBeUndefined();
  action(host, "Mark").click();
  await settle();
  expect(action(host, "Check outcome")).toBeTruthy();
  refresh();
  await settle();
  expect(action(host, second.name).getAttribute("aria-pressed")).toBe("true");
  expect(action(host, "Check outcome")).toBeUndefined();
  expect(ipc.views.mock.calls.filter(([args]) => args.request.op === "command")).toHaveLength(3);
  expect(ipc.views.mock.calls.some(([args]) => "generation" in args.request || "digest" in args.request)).toBe(false);
});
