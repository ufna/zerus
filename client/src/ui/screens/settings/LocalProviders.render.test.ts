// @vitest-environment happy-dom
import { createComponent, createRoot, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import { setExtensionsPaused } from "../../../extensions/diagnostics";
import { providerInventory, providerRegistry, type InstalledProvider } from "../../../extensions/localProviders";
import { providerAdapters } from "../../../extensions/providerAdapters";
import { checkedTargets, providerModelSource, validRemoteFolder, type SessionTarget } from "../../../extensions/providerTargets";
import { localProviders, providerWorkspace, publishInstalledProviders, sameInstallation } from "../../../extensions/providerWorkspace";
import { pageWorkspaces } from "../../../extensions/workspacePages";
import { setAccountsPage } from "../../../store/accounts";
import { applyBatch } from "../../../store/catalog";
import { modelServers } from "../../../store/modelServers";
import { settingsReady } from "../../../store/settings";
import { machineMeta, rowOut } from "../../../store/testing";
import { detailTab, page, setDetailTab, setPage } from "../../../store/ui";
import { emptyAccounts, emptyBatch, emptyUsage, type Account, type MachineMeta } from "../../../types";
import { ProviderPage } from "../../providers/ProviderScreen";
import { ExtensionsSection } from "./Extensions";
import { settingsIndex } from "./search";
import { SECTIONS } from "./sections";

const ipc = vi.hoisted(() => ({ registry: vi.fn(), views: vi.fn(), tools: vi.fn(), receipts: vi.fn(), servers: vi.fn() }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: async () => () => {} }));
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<object>(), invoke: (name: string, args: unknown) => {
    if (name === "extension_packages_list") return Promise.resolve({ revision: 1, packages: [] });
    if (name === "cancel_content_search" || name === "reset_archive_pages") return Promise.resolve();
    if (name === "local_provider") {
      const { request } = args as { request: { op: string; action?: string } };
      if (request.op === "tool") return request.action === "receipt" ? ipc.receipts(args) : ipc.tools(args);
      return ipc.registry(args);
    }
    if (name === "provider_views") return ipc.views(args);
    if (name.startsWith("model_server")) return ipc.servers(name);
    throw new Error(name);
  },
}));

const first = { id: "org.counter", name: "<b>Counter</b>", digest: "a".repeat(64), generation: "1".repeat(32), enabled: false };
const active = { ...first, enabled: true, generation: "2".repeat(32) };
const second = { id: "studio.notes", name: "Notes", digest: "b".repeat(64), generation: "3".repeat(32), enabled: true };
const ready = { ...first, session: { targets: 3, phase: "ready", expires: null } } as const;
const running = { ...active, session: { targets: 3, phase: "active", expires: 2000000000 } } as const;
const renewing = { ...running, generation: "5".repeat(32), enabled: false,
  session: { ...running.session, phase: "renewing", renewUntil: running.session.expires + 3600 } } as const;
const ended = { ...first, generation: "4".repeat(32), session: { ...running.session, phase: "ended" } } as const;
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
  ipc.tools.mockResolvedValue({ status: "disconnected" });
  ipc.receipts.mockResolvedValue({ status: "empty" });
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
  vi.unstubAllGlobals();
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

it("keeps installed sessions behind one native approval and lets the user disable them during diagnostics", async () => {
  const closing = { ...ended, generation: "5".repeat(32), session: { ...ended.session, phase: "closing" } } as const;
  ipc.registry.mockResolvedValueOnce(inventory(second)).mockResolvedValueOnce(inventory(second, ready))
    .mockResolvedValueOnce(inventory(second, running)).mockResolvedValueOnce(inventory(second, closing))
    .mockResolvedValueOnce(inventory(second, ended)).mockResolvedValueOnce(inventory(second));
  mount(ExtensionsSection);
  await settle();
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  add().click();
  await settle();
  expect(card(ready).textContent).toContain("Agent sessions (3)");
  expect(card(ready).textContent).toContain("By default, all sessions use Codex on this computer.");
  expect(card(ready).textContent).toContain("account permissions");
  expect(card(ready).textContent).toContain("combined limit for launches and messages is 128");
  expect(card(ready).textContent).not.toContain("short note");
  expect(card(ready).textContent).not.toContain("cannot read your conversations");
  expect(action(card(ready), "Remove…")).toBeTruthy();
  expect(ipc.views).not.toHaveBeenCalled();
  const retired = action(card(ready), "Enable…");
  retired.click();
  await settle();
  document.body.append(retired);
  retired.click();
  expect(ipc.views).toHaveBeenCalledExactlyOnceWith({ request: { op: "groups", provider: running.id } });
  search("Codex sessions");
  expect(card(second)).toBeNull();
  expand(running);
  expect(card(running).textContent).toContain("Expires ");
  expect(action(card(running), "Remove…")).toBeUndefined();
  const entry = providerRegistry.inventory()!.providers[1];
  expect(providerRegistry.change("remove", entry)).toBeUndefined();
  action(card(running), "Open").click();
  const view = mount(ProviderPage);
  await settle();
  expect(view.querySelector("header")?.textContent).toContain("direct agents");
  setExtensionsPaused(true);
  expect(localProviders()).toEqual([]);
  expect(card(running).textContent).toContain("Session access active");
  expect(card(running).textContent).not.toContain("Paused for diagnostics");
  expect(action(card(running), "Open")).toBeUndefined();
  action(card(running), "Disable").click();
  await settle();
  expect(providerRegistry.change("disable", entry)).toBeUndefined();
  const finish = action(card(closing), "Finish disabling");
  expect(finish.disabled).toBe(false);
  finish.click();
  await settle();
  setExtensionsPaused(false);
  document.body.append(finish);
  finish.click();
  expect(localProviders()).toEqual([second.id]);
  expand(ended);
  expect(card(ended).textContent).toContain("Access ended");
  expect(card(ended).textContent).toContain("add its file again");
  expect(action(card(ended), "Enable…")).toBeUndefined();
  expect(providerRegistry.change("enable", providerRegistry.inventory()!.providers[1])).toBeUndefined();
  action(card(ended), "Remove…").click();
  await settle();
  expect(card(ended)).toBeNull();
  expect(requests()).toEqual([
    { op: "list" }, { op: "add" }, pin("enable", ready), pin("disable", running), pin("disable", closing), pin("remove", ended),
  ].map(request => ({ request })));
});

it("shows optional result notes before approval and during use without granting access from the renderer", async () => {
  const draft = { ...ready, session: { ...ready.session, resultTextBytes: 384 } } as const;
  const enabled = { ...running, session: { ...running.session, resultTextBytes: 384, placements: [
    { agent: "codex", computer: "" }, { agent: "claude", computer: "mac" }, { agent: "codex", computer: "mac" },
  ] } } as const;
  ipc.registry.mockResolvedValueOnce(inventory()).mockResolvedValueOnce(inventory(draft))
    .mockResolvedValueOnce(inventory(enabled, second));
  mount(ExtensionsSection);
  await settle();
  add().click();
  await settle();
  const notice = "Agents can include a short note (up to 384 bytes) with a result. This provider can save these notes and forward them to other agents without asking again.";
  expect(card(draft).querySelector(".extension-summary")?.textContent).toBe("Agent sessions (3) with result notes");
  expect(card(draft).textContent).toContain(notice);
  expect(card(draft).querySelector(".session-permissions")?.textContent).toContain(notice);
  expect(card(draft).querySelector("details")?.textContent).toContain(draft.digest);
  expect(card(draft).querySelector("details")?.textContent).not.toContain(notice);
  expect(ipc.views).not.toHaveBeenCalled();
  action(card(draft), "Enable…").click();
  await settle();
  expect(card(enabled).querySelector(".extension-summary")?.textContent).toContain("result notes");
  expand(enabled);
  expect(card(enabled).textContent).toContain(notice);
  expect(card(enabled).textContent).toContain("Claude on mac");
  action(card(enabled), "Open").click();
  const view = mount(ProviderPage);
  await settle();
  expect(view.querySelector("header")?.textContent).toContain(notice);
  action(view, second.name).click();
  await settle();
  expect(view.querySelector("header")?.textContent).not.toContain(notice);
  expect(document.querySelector("dialog")).toBeNull();
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, { op: "add" }, pin("enable", draft)]);
});

it.each([false, true])("discloses session documents on enable, renewal and the provider page (notes %s)", async notes => {
  const features = { documentBytes: 65_536, ...(notes && { resultTextBytes: 384 as const }) } as const;
  const draft = { ...ready, session: { ...ready.session, ...features } };
  const enabled = { ...running, session: { ...running.session, ...features } };
  ipc.registry.mockResolvedValueOnce(inventory(draft)).mockResolvedValue(inventory(enabled, second));
  mount(ExtensionsSection);
  await settle();
  const notice = "Assignments and replies can each include up to 64 KiB of text. This provider can save the text and share it with other agents without asking again.";
  const summary = card(draft).querySelector(".extension-summary")?.textContent;
  expect(summary).toContain("text documents");
  expect(summary?.includes("result notes")).toBe(notes);
  expand(draft);
  expect(card(draft).querySelector(".session-permissions")?.textContent).toContain(notice);
  action(card(draft), "Enable…").click();
  await settle();
  action(card(enabled), "Extend access…").click();
  await settle();
  expand(enabled);
  expect(card(enabled).querySelector(".session-permissions")?.textContent).toContain(notice);
  action(card(enabled), "Open").click();
  const view = mount(ProviderPage);
  await settle();
  expect(view.querySelector("header")?.textContent).toContain(notice);
  expect(view.querySelector("header")?.textContent?.includes("384 bytes")).toBe(notes);
  action(view, second.name).click();
  await settle();
  expect(view.querySelector("header")?.textContent).not.toContain(notice);
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("enable", draft), pin("renew", enabled)]);
});

it("discloses Codex interruption without letting the renderer grant it on enable or renewal", async () => {
  const permissions = { interrupt: 1, operationLimit: 512, documentBytes: 65_536 } as const;
  const draft = { ...ready, session: { ...ready.session, ...permissions } };
  const enabled = { ...running, session: { ...running.session, ...permissions } };
  const plain = { ...second, session: running.session };
  ipc.registry.mockResolvedValueOnce(inventory(draft)).mockResolvedValue(inventory(enabled, plain));
  mount(ExtensionsSection);
  await settle();
  expect(card(draft).querySelector(".extension-summary")?.textContent).toContain("can interrupt Codex turns it started");
  expand(draft);
  const text = card(draft).querySelector(".session-permissions")?.textContent;
  expect(text).toContain("its message started the current Codex turn");
  expect(text).toContain("New input just after the check");
  expect(text).toContain("one operation");
  expect(text).toContain("Escape at most once");
  expect(text).toContain("512");
  expect(text).toContain("64 KiB");
  action(card(draft), "Enable…").click();
  await settle();
  action(card(enabled), "Extend access…").click();
  await settle();
  expand(enabled);
  expect(card(enabled).querySelector(".session-permissions")?.textContent).toEqual(text);
  action(card(enabled), "Open").click();
  const view = mount(ProviderPage);
  await settle();
  expect(view.querySelector("header")?.textContent).toContain("Escape at most once");
  action(view, plain.name).click();
  await settle();
  expect(view.querySelector("header")?.textContent).not.toContain("Escape at most once");
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("enable", draft), pin("renew", enabled)]);
});

it("keeps Disable and Remove available during a companion run and drops its late reply", async () => {
  let finish!: () => void;
  ipc.registry.mockResolvedValueOnce(inventory(running)).mockResolvedValueOnce(inventory(ended))
    .mockResolvedValueOnce(inventory());
  ipc.tools.mockResolvedValueOnce({ status: "connected", label: "Reports", kit: "8".repeat(64),
    actions: [{ id: "read", label: "Report", description: "Read a report.", fields: [] }] })
    .mockReturnValueOnce(new Promise(resolve => {
      finish = () => resolve({ status: "done", message: "Earlier result" });
    }));
  mount(ExtensionsSection);
  await settle();
  action(card(running), "Open").click();
  const view = mount(ProviderPage);
  await settle();
  view.querySelector<HTMLButtonElement>(".provider-tools button[aria-expanded=false]")!.click();
  const select = view.querySelector("select")!;
  select.value = "read";
  select.dispatchEvent(new Event("change", { bubbles: true }));
  action(view, "Review action…").click();
  expect(ipc.tools).toHaveBeenCalledTimes(2);
  expect(action(view, "Disconnect").disabled).toBe(true);
  expect(providerRegistry.pending()).toBeUndefined();
  const disable = action(card(running), "Disable");
  expect(document.getElementById(disable.getAttribute("aria-describedby")!)?.textContent).toContain("may keep running");
  disable.click();
  await settle();
  expect(view.querySelector(".provider-tools")).toBeNull();
  expand(ended);
  action(card(ended), "Remove…").click();
  await settle();
  finish();
  await settle();
  expect(card(ended)).toBeNull();
  expect(view.textContent).not.toContain("Earlier result");
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("disable", running), pin("remove", ended)]);
  expect(ipc.views).toHaveBeenCalledOnce();
});

it("keeps the last tool result visible on collapsed session cards after expiry and disable", async () => {
  vi.useFakeTimers();
  const expired = { ...ended, generation: "5".repeat(32), session: { ...ended.session, phase: "expired" } } as const;
  const receipt = { status: "running", kit: "8".repeat(64), scope: "7".repeat(64),
    label: "Read a report", operation: "read", started: 1_798_000_000 };
  ipc.registry.mockResolvedValueOnce(inventory(running)).mockResolvedValueOnce(inventory(expired))
    .mockResolvedValueOnce(inventory(ended));
  ipc.receipts.mockResolvedValueOnce(receipt).mockResolvedValueOnce(receipt)
    .mockResolvedValue({ ...receipt, status: "done", message: "Export completed" });
  mount(ExtensionsSection);
  await settle();
  expect(card(running).getAttribute("data-expanded")).toBe("false");
  expect(card(running).textContent).toContain("may keep running");
  refresh();
  await settle();
  expect(card(expired).textContent).toContain("Access expired");
  expect(card(expired).textContent).toContain("Read a report");
  action(card(expired), "Finish disabling").click();
  await settle();
  expect(card(ended).textContent).toContain("Access ended");
  expect(card(ended).textContent).toContain("Export completed");
  expect(card(ended).textContent).not.toContain("may keep running");
  await vi.advanceTimersByTimeAsync(15_000);
  expect(ipc.receipts.mock.calls.map(([args]) => args.request)).toEqual([running, expired, ended].map(item => ({
    ...pin("tool", item), digest: item.digest, action: "receipt",
  })));
  expect(ipc.tools).not.toHaveBeenCalled();
});

const mac = "73310932-d95e-42ff-9456-c6c3b4119e19";
const other = "4ea1b08a-1647-47a2-8b05-f8d3c03b236b";
function peer(computer: string, extra: Partial<MachineMeta> = {}, status = "live") {
  const change = (status: string) => ({ computer, status, attempt: 0 });
  applyBatch({ ...emptyBatch(), computers: [change(status)],
    machines: [{ computer, machine: machineMeta(computer, {}, { platform: "macos", machine_id: mac, ...extra }) }] });
  cleanup.push(() => applyBatch({ ...emptyBatch(), computers: [change("ended")] }));
}
const combo = (name: string) => card(ready).querySelector<HTMLButtonElement>(`[role=combobox][aria-label="${name}"]`)!;
const choices = (name: string) => {
  combo(name).click();
  return [...document.querySelectorAll<HTMLButtonElement>("[role=option]")];
};
const choose = (name: string, value: string) => choices(name).find(option => option.dataset.value === value)!.click();
const review = () => action(card(ready), "Review and enable…");
const separate = (index: number) => card(ready).querySelector<HTMLButtonElement>(
  `[role=switch][aria-label="Separate folder for session ${index}"]`)!;
const folder = (index?: number) => card(ready).querySelector<HTMLInputElement>(
  index ? `[aria-label="Folder for session ${index} on mac"]` : '[aria-label="Folder on mac"]')!;
function path(value: string, index?: number) {
  const input = folder(index);
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}
async function setup(localOnly = false, targets = 3) {
  const member = (host: string, provider: string, id: string, label = id) =>
    ({ host, provider, id, label, online: true, installed: true, state: "ready" });
  const account = { key: "test", provider: "claude", usage: emptyUsage(),
    members: localOnly ? [member("", "claude", "review", "Ревью")] :
      [member("mac", "claude", "remote"), member("", "claude", "native-claude", "Local"),
        member("mac", "codex", "work"), member("mac", "codex", "other/path")] } as Account;
  vi.spyOn(bridge, "accountFiltersView").mockResolvedValue({ ...emptyAccounts(), accounts: [account] });
  cleanup.push(() => setAccountsPage(emptyAccounts()));
  peer("mac");
  ipc.registry.mockResolvedValueOnce(inventory({ ...ready, session: { ...ready.session, targets } }));
  mount(ExtensionsSection);
  await settle();
  expand(ready);
  action(card(ready), "Choose agents and computers").click();
  await settle();
}

it("offers only existing Kimi Code sessions and preserves the exact native conversation", async () => {
  await setup(false, 1);
  const selected = { session_id: other, run_id: "c4c58e82-8a11-48b2-a0f2-a459a60ea2f6",
    launch_id: "ae22bd27-083e-4aa3-96b6-a12fc6779841", conversation_id: "session_b1107988-c847-4304-b24a-0d007f10c624" };
  const row = rowOut("mac", 478, { agent: "kimi", name: "kimi/test/reviewer", state: "running",
    tracked: true, cwd: "/example", ...selected });
  applyBatch({ ...emptyBatch(), upserts: [row] });
  cleanup.push(() => applyBatch({ ...emptyBatch(), removes: [{ computer: "mac", key: row.key }] }));
  choose("Computer for session 1", "mac/" + mac);
  choose("Agent for session 1", "kimi");
  expect(card(ready).querySelector(".provider-reuse")).toBeNull();
  expect(separate(1)).toBeNull();
  expect(review().disabled).toBe(true);
  const pick = card(ready).querySelector<HTMLButtonElement>(".provider-picker button")!;
  expect(pick.textContent).toContain(row.row.name);
  pick.click();
  expect(review().disabled).toBe(false);
  const target = { agent: "kimi", computer: "mac", machine: mac, selected } as const;
  expect(checkedTargets([{ agent: "kimi", computer: "" }], 1)).toBeUndefined();
  expect(checkedTargets([{ ...target, agent: "claude" }], 1)).toBeUndefined();
  for (const conversation_id of [other, "session_" + mac, "session_00000000-0000-0000-0000-000000000000"]) {
    applyBatch({ ...emptyBatch(), upserts: [{ ...row, row: { ...row.row, conversation_id } }] });
    expect(review().disabled).toBe(true);
    if (conversation_id !== "session_" + mac)
      expect(checkedTargets([{ ...target, selected: { ...selected, conversation_id } }], 1)).toBeUndefined();
  }
  applyBatch({ ...emptyBatch(), upserts: [row] });
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(requests()[1].request.targets).toStrictEqual([target]);
});

it("keeps the approved existing run across an edit and refuses replacement or duplicate sessions", async () => {
  await setup();
  const selected = { session_id: other, run_id: "c4c58e82-8a11-48b2-a0f2-a459a60ea2f6",
    launch_id: "ae22bd27-083e-4aa3-96b6-a12fc6779841", conversation_id: "b1107988-c847-4304-b24a-0d007f10c624" };
  const row = rowOut("mac", 477, { agent: "codex", name: "codex/test/reviewer", state: "running",
    tracked: true, cwd: "/private/not-in-renderer-input", ...selected });
  applyBatch({ ...emptyBatch(), upserts: [row] });
  cleanup.push(() => applyBatch({ ...emptyBatch(), removes: [{ computer: "mac", key: row.key }] }));
  const activate = (n: number) => {
    choose("Computer for session " + n, "mac/" + mac);
    separate(n).click();
    path("/private/unused", n);
    const node = card(ready).querySelectorAll<HTMLDivElement>(".provider-slot")[n - 1];
    node.querySelector<HTMLButtonElement>(".provider-reuse")!.click();
    expect(separate(n)).toBeNull();
    expect(folder(n)).toBeNull();
    const pick = node.querySelector<HTMLButtonElement>(".provider-picker button")!;
    expect(pick.textContent).toContain(row.row.name);
    pick.click();
    return node;
  };
  activate(1);
  expect(review().disabled).toBe(false);
  const second = activate(2);
  expect(review().disabled).toBe(true);
  expect(card(ready).textContent).toContain("Choose a different session");
  second.querySelector<HTMLButtonElement>(".provider-reuse")!.click();
  expect(separate(2).getAttribute("aria-checked")).toBe("false");
  expect(folder().value).toBe("");
  choose("Computer for session 2", "");
  expect(review().disabled).toBe(false);
  applyBatch({ ...emptyBatch(), upserts: [{ ...row, row: { ...row.row, run_id: mac } }] });
  expect(review().disabled).toBe(true);
  expect(card(ready).textContent).toContain("This session changed");
  applyBatch({ ...emptyBatch(), upserts: [row] });
  expect(review().disabled).toBe(false);
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  const reused = { agent: "codex", computer: "mac", machine: mac, selected } as const;
  expect(requests()[1].request.targets[0]).toStrictEqual(reused);
  expect(checkedTargets([{ ...reused, separateFolder: true }], 1)).toBeUndefined();
  expect(checkedTargets([{ ...reused, model: "test" }], 1)).toBeUndefined();
  expect(checkedTargets([{ ...reused, effort: "high" }], 1)).toBeUndefined();
  expect(checkedTargets([{ ...reused, folder: "/project", separateFolder: true }], 1)).toBeUndefined();
  expect(JSON.stringify(requests()[1])).not.toContain("/private/");
});

function modelProfiles(revision = 1, auth = "same", supported = true, model = "") {
  const member = (host: string, provider: string, id: string, key: string) => ({
    host, provider, id, key, label: id, installed: true, online: true, state: "ready",
    model_supported: supported, auth_revision: auth, home: "/private/profile", model,
  });
  const accounts = [
    { key: "shared-group", provider: "codex", usage: emptyUsage(),
      members: [member("mac", "codex", "work", "remote-key"), member("", "codex", "work", "local-key")] },
    { key: "other-group", provider: "claude", usage: emptyUsage(),
      members: [member("", "claude", "work", "claude-key"), member("", "codex", "other", "other-key")] },
  ] as Account[];
  // Keep the shared Accounts loader in legacy ordering for the other fixtures.
  const view = { ...emptyAccounts(), accounts };
  vi.mocked(bridge.accountFiltersView).mockResolvedValue(view);
  setAccountsPage({ ...view, revision });
}
const catalog = (...ids: string[]): bridge.AccountModelCatalog => ({
  models: ids.map(id => ({ id, label: id, effort_options: [] })),
  defaults: { model: "not-an-option", effort: "" }, provider_defaults: { model: "", effort: "" }, effort_supported: false,
});

it("offers models by exact local and remote profiles, with defaults omitted from the launch request", async () => {
  const longest = "m".repeat(120);
  const read = vi.spyOn(bridge, "accountProfileModels").mockImplementation(async (_, profile) =>
    catalog(profile + ".v2", "bad/id", "-flags", "", longest + "x", longest));
  await setup();
  modelProfiles();
  choose("Computer for session 2", "mac/" + mac);
  choose("Agent for session 3", "claude");
  await settle();
  path("/project");
  expect(read).not.toHaveBeenCalled();
  expect(combo("Model for session 1")).toBeNull();
  for (const n of [1, 2, 3]) choose("Account for session " + n, "work");
  await settle();
  const expected = { computer: "", provider: "codex", id: "work", home: "/private/profile", auth_revision: "same" };
  expect(read.mock.calls).toEqual([
    ["shared-group", "local-key", expected],
    ["shared-group", "remote-key", { ...expected, computer: "mac", machine: mac }],
    ["other-group", "claude-key", { ...expected, provider: "claude" }],
  ]);
  const first = choices("Model for session 1");
  expect(first.map(option => option.dataset.value)).toEqual(["", "local-key.v2", longest]);
  first[1].click();
  separate(1).click();
  combo("Model for session 2").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
  expect(combo("Model for session 2").textContent).toBe("remote-key.v2");
  expect(combo("Model for session 3").textContent).toBe("Account defaults");
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(requests()[1].request.targets).toStrictEqual([
    { agent: "codex", computer: "", account: "work", model: "local-key.v2", separateFolder: true },
    { agent: "codex", computer: "mac", account: "work", model: "remote-key.v2", machine: mac, folder: "/project" },
    { agent: "claude", computer: "", account: "work" },
  ]);
});

const effortCatalog = (levels: string[]): bridge.AccountModelCatalog => ({
  ...catalog(), effort_supported: true,
  models: [
    { id: "one", label: "One", effort_options: levels },
    { id: "two", label: "Two", effort_options: ["medium"] },
    { id: "plain", label: "Plain", effort_options: [] },
  ],
});

const openai = { name: "work", base_url: "https://models.example/api", kind: "openai", session_preview: true,
  protocol: "", has_key: true, ssh: "gpu", status: ["read"], up: ["start"] };
const anthropic = { ...openai, name: "lab", kind: "anthropic", base_url: "http://127.0.0.1:8080" };
function discoverServers(rows: Partial<bridge.ModelServer>[]) {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  ipc.servers.mockResolvedValue(rows);
  cleanup.push(createRoot(stop => {
    pageWorkspaces.find(item => item.id === "workspace.model-servers")!.mount();
    return stop;
  }));
}
const serverPicker = (index: number) => "Account or model server for session " + index;
const serverModel = (index: number) => card(ready).querySelector<HTMLInputElement>(
  'input[aria-label="Model for session ' + index + '"]')!;
function enterModel(index: number, model: string) {
  const field = serverModel(index);
  field.value = model;
  field.dispatchEvent(new Event("input", { bubbles: true }));
}

it("offers only compatible direct servers before visiting their page and sends exact local choices without probing", async () => {
  discoverServers([openai, anthropic, { ...openai, name: "off", session_preview: false },
    { ...openai, name: "catalog", protocol: "model-catalog/2" }]);
  const read = vi.spyOn(bridge, "accountProfileModels").mockResolvedValue(effortCatalog(["high"]));
  await setup();
  modelProfiles();
  const first = choices(serverPicker(1));
  expect(first.map(option => option.textContent)).toEqual([
    "Automatic at launch", "work", "other", "Model server work (https://models.example/api)",
  ]);
  first[1].click();
  await settle();
  choose("Model for session 1", "one");
  choose("Effort for session 1", "high");
  choices(serverPicker(1)).at(-1)!.click();
  expect(combo("Effort for session 1")).toBeNull();
  expect(review().disabled).toBe(true);
  enterModel(1, "bad/../id");
  expect(serverModel(1).getAttribute("aria-invalid")).toBe("true");
  expect(review().disabled).toBe(true);
  enterModel(1, "vendor/Model-2.0:tag@a+b");
  separate(1).click();
  choose("Agent for session 2", "claude");
  const second = choices(serverPicker(2));
  expect(second.map(option => option.textContent)).toEqual([
    "Automatic at launch", "work", "Model server lab (http://127.0.0.1:8080)",
  ]);
  second.at(-1)!.click();
  enterModel(2, "small");
  expect(review().disabled).toBe(false);
  expect(read).toHaveBeenCalledOnce();
  expect(bridge.accountFiltersView).toHaveBeenCalledExactlyOnceWith(true, [""]);
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(ipc.servers).toHaveBeenCalledExactlyOnceWith("model_servers_list");
  expect(requests()[1].request.targets).toStrictEqual([
    { agent: "codex", computer: "", server: { name: "work", root: openai.base_url }, model: "vendor/Model-2.0:tag@a+b", separateFolder: true },
    { agent: "claude", computer: "", server: { name: "lab", root: anthropic.base_url }, model: "small" },
    { agent: "codex", computer: "" },
  ]);
});

it("refreshes local choices after a refused server review, then clears the server on route, reuse or account changes", async () => {
  discoverServers([openai]);
  await setup();
  const pick = () => choices(serverPicker(1)).find(option => option.textContent?.startsWith("Model server ") &&
    !option.hasAttribute("aria-disabled"))!.click();
  pick();
  enterModel(1, "small");
  const previous = { agent: "codex", computer: "", server: { name: openai.name, root: openai.base_url }, model: "small" } as const;
  expect(checkedTargets([previous], 1)).toStrictEqual([previous]);
  let finish!: () => void;
  ipc.servers.mockReturnValueOnce(new Promise(resolve => {
    finish = () => resolve([{ ...openai, base_url: "https://new.example" }]);
  }));
  ipc.registry.mockRejectedValueOnce("destination").mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  expect(review().disabled).toBe(true);
  expect(checkedTargets([previous], 1)).toBeUndefined();
  finish();
  await settle();
  expect(ipc.servers.mock.calls).toEqual([["model_servers_list"], ["model_servers_list"]]);
  expect(group().querySelector("[role=alert]")?.textContent).toContain("Settings > Model servers");
  expect(checkedTargets([previous], 1)).toBeUndefined();
  const button = combo(serverPicker(1));
  button.click();
  button.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  expect(button.textContent).toContain("https://models.example/api) (unavailable)");
  expect(serverModel(1).disabled).toBe(true);
  expect(review().disabled).toBe(true);
  pick();
  expect(combo(serverPicker(1)).textContent).toContain("https://new.example");
  expect(serverModel(1).value).toBe("");
  enterModel(1, "small");
  expect(review().disabled).toBe(false);
  ipc.servers.mockRejectedValueOnce(new Error("read failed"));
  await modelServers.refreshList();
  expect(review().disabled).toBe(true);
  choose("Computer for session 1", "mac/" + mac);
  await modelServers.refreshList();
  expect(serverModel(1)).toBeNull();
  expect(choices("Account for session 1").map(option => option.dataset.value)).toEqual(["", "work"]);
  choose("Computer for session 1", "");
  await settle();
  pick();
  enterModel(1, "small");
  const reuse = card(ready).querySelector<HTMLButtonElement>(".provider-reuse")!;
  reuse.click();
  expect(serverModel(1)).toBeNull();
  reuse.click();
  expect(combo(serverPicker(1)).textContent).toBe("Automatic at launch");
  pick();
  enterModel(1, "small");
  choose(serverPicker(1), "");
  expect(serverModel(1)).toBeNull();
  expect(requests().map(call => call.request.op)).toEqual(["list", "enable", "list"]);
});

it("rechecks the exact launch shape, server configuration and model limits independently of account catalogs", async () => {
  const name = "_" + "a".repeat(63), root = "https://models.example/".padEnd(512, "x");
  const server = { name, root }, model = "x".repeat(120);
  const target = { agent: "codex", computer: "", server, model } as const;
  const invalid = [
    { ...openai, session_preview: false }, { ...openai, name: "legacy", session_preview: undefined },
    { ...openai, name: "other", protocol: "model-catalog/2" }, { ...openai, name: "future", protocol: "unknown" },
    { ...openai, name: "duplicate" }, { ...anthropic, name: "duplicate" },
    ...["", ".hidden", "-option", name + "a", "bad/id"].map(name => ({ ...openai, name })),
    ...["file:///local", "https://u@models.example", "https://models.example?user", "http://host:0", "http://a/../b",
      "http://a/b/", "https://models.example/v1", root + "x"].map((base_url, i) => ({ ...openai, name: "bad" + i, base_url })),
  ];
  discoverServers([{ ...openai, name, base_url: root }, ...invalid]);
  await settle();
  expect(checkedTargets([target], 1)).toStrictEqual([target]);
  for (const row of invalid)
    expect(checkedTargets([{ ...target, server: { name: row.name, root: row.base_url } }], 1)).toBeUndefined();
  const remote = { computer: "mac", machine: mac, folder: "/project" };
  peer("mac");
  for (const patch of [
    { server: null }, { server: { ...server, key: "hidden" } }, { server: { name } }, { server: { root } },
    { agent: "kimi" }, { agent: "claude" }, { account: "work" }, { effort: "high" }, { selected: {} }, remote,
    { folder: "/project" }, { separateFolder: false }, { unknown: true },
    ...[undefined, null, "", ".", "..", "-flags", "/model", "a//b", "a/.", "a/../b", "a/", "a b", "a?", "я", model + "x"]
      .map(model => ({ model })),
  ]) expect(checkedTargets([{ ...target, ...patch } as SessionTarget], 1)).toBeUndefined();
  modelServers.suspendDiscovery();
  expect(checkedTargets([target], 1)).toBeUndefined();
});

it("offers only adapter levels on the exact model and profile, preserving explicit none and omitted effort", async () => {
  const common = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];
  vi.spyOn(bridge, "accountProfileModels").mockImplementation(async (_, profile) =>
    effortCatalog(profile === "remote-key" ? ["none"] : [...common, "persistent", "HIGH", "high", "", "low ", "future"]));
  await setup();
  modelProfiles();
  choose("Computer for session 2", "mac/" + mac);
  choose("Agent for session 3", "claude");
  await settle();
  path("/project");
  for (const n of [1, 2, 3]) choose("Account for session " + n, "work");
  await settle();
  for (const n of [1, 2, 3]) {
    expect(combo("Effort for session " + n)).toBeNull();
    choose("Model for session " + n, "one");
    expect(combo("Effort for session " + n).textContent).toBe("Default effort");
  }
  const local = choices("Effort for session 1");
  expect(local.map(option => option.dataset.value)).toEqual(["", ...common, "persistent"]);
  local.at(-1)!.click();
  const remote = choices("Effort for session 2");
  expect(remote.map(option => option.dataset.value)).toEqual(["", "none"]);
  remote[1].click();
  const claude = choices("Effort for session 3");
  expect(claude.map(option => option.dataset.value)).toEqual(["", ...common]);
  claude[0].click();
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(requests()[1].request.targets).toStrictEqual([
    { agent: "codex", computer: "", account: "work", model: "one", effort: "persistent" },
    { agent: "codex", computer: "mac", account: "work", model: "one", effort: "none", machine: mac, folder: "/project" },
    { agent: "claude", computer: "", account: "work", model: "one" },
  ]);
});

it("requires a decision for a stale level after model changes or a catalog withdrawing effort", async () => {
  const read = vi.spyOn(bridge, "accountProfileModels").mockResolvedValue(effortCatalog(["high"]));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  await settle();
  choose("Model for session 1", "plain");
  expect(combo("Effort for session 1")).toBeNull();
  choose("Model for session 1", "one");
  choose("Effort for session 1", "high");
  choose("Model for session 1", "two");
  expect(review().disabled).toBe(true);
  expect(combo("Effort for session 1").textContent).toBe("high (unavailable)");
  expect(card(ready).textContent).toContain("Effort is unavailable for the selected model.");
  choose("Effort for session 1", "medium");
  expect(review().disabled).toBe(false);
  read.mockResolvedValue({ ...effortCatalog(["high"]), effort_supported: false });
  modelProfiles(2, "same", true, "updated");
  expect(review().disabled).toBe(true);
  await settle();
  const level = combo("Effort for session 1");
  level.click();
  level.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  expect(level.textContent).toBe("medium (unavailable)");
  expect(review().disabled).toBe(true);
  review().click();
  expect(requests()).toHaveLength(1);
  choose("Effort for session 1", "");
  expect(combo("Effort for session 1")).toBeNull();
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(requests()[1].request.targets[0]).toStrictEqual({ agent: "codex", computer: "", account: "work", model: "two" });
});

it("does not transfer effort to a replacement account with the same model or a reused session", async () => {
  vi.spyOn(bridge, "accountProfileModels").mockResolvedValue(effortCatalog(["low"]));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  await settle();
  choose("Model for session 1", "one");
  choose("Effort for session 1", "low");
  setAccountsPage(emptyAccounts());
  const account = combo("Account for session 1");
  account.click();
  account.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  expect(account.textContent).toBe("work (unavailable)");
  expect(combo("Effort for session 1").textContent).toBe("low (unavailable)");
  expect(review().disabled).toBe(true);
  modelProfiles(2, "replacement");
  await settle();
  choose("Model for session 1", "one");
  expect(combo("Effort for session 1").textContent).toBe("low (unavailable)");
  expect(review().disabled).toBe(true);
  choose("Effort for session 1", "low");
  expect(review().disabled).toBe(false);
  const reuse = card(ready).querySelector<HTMLButtonElement>(".provider-reuse")!;
  reuse.click();
  expect(combo("Effort for session 1")).toBeNull();
  reuse.click();
  choose("Account for session 1", "work");
  await settle();
  choose("Model for session 1", "one");
  expect(combo("Effort for session 1").textContent).toBe("Default effort");
});

it("rechecks the effort, adapter and model at submission", async () => {
  await setup();
  modelProfiles();
  const row = { agent: "claude", computer: "", account: "work", model: "one", effort: "high" } as const;
  const choices = new Map([["one", "One"], ["two", "Two"]]);
  const efforts = new Map([["one", ["high", "persistent", "wrong"]], ["two", ["low"]]]);
  const known = [{ key: providerModelSource(row)!.key, choices, efforts }];
  expect(checkedTargets([row], 1, known)).toStrictEqual([row]);
  for (const effort of ["", "HIGH", "high ", "persistent", "wrong", "low"])
    expect(checkedTargets([{ ...row, effort }], 1, known)).toBeUndefined();
  expect(checkedTargets([{ ...row, model: "two" }], 1, known)).toBeUndefined();
  expect(checkedTargets([{ agent: "claude", computer: "", account: "work", effort: "high" }], 1, known)).toBeUndefined();
  expect(checkedTargets([row], 1, [{ key: known[0].key, choices }])).toBeUndefined();
});

it("shares pending and finished profile reads only while the profile has a slot", async () => {
  let release!: () => void;
  const read = vi.spyOn(bridge, "accountProfileModels")
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(catalog("shared")); }))
    .mockResolvedValue(catalog("fresh"));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  choose("Account for session 2", "work");
  expect(read).toHaveBeenCalledOnce();
  expect(combo("Model for session 2").disabled).toBe(true);
  release();
  await settle();
  choose("Model for session 1", "shared");
  choose("Account for session 3", "work");
  choose("Model for session 3", "shared");
  setAccountsPage(old => ({ ...old, revision: 2, catalog_loading: true }));
  expect(review().disabled).toBe(true);
  modelProfiles(3);
  setAccountsPage(old => ({ ...old, revision: 4, accounts: old.accounts.slice(0, 1) }));
  await settle();
  expect(review().disabled).toBe(false);
  expect(read).toHaveBeenCalledOnce();
  for (const n of [1, 2, 3]) choose("Account for session " + n, "");
  choose("Account for session 1", "work");
  await settle();
  expect(read).toHaveBeenCalledTimes(2);
  choose("Model for session 1", "fresh");
});

it("ignores an abandoned in-flight read even when the exact profile is selected again", async () => {
  let release!: () => void;
  const read = vi.spyOn(bridge, "accountProfileModels")
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(catalog("abandoned")); }))
    .mockResolvedValue(catalog("new"));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  choose("Account for session 1", "");
  choose("Account for session 1", "work");
  await settle();
  release();
  await settle();
  expect(read).toHaveBeenCalledTimes(2);
  const options = choices("Model for session 1");
  expect(options.map(choice => choice.dataset.value)).toEqual(["", "new"]);
  options[1].click();
});

it("drops late model reads on an account change and clears dependent fields when switching to reuse", async () => {
  let release!: () => void;
  const read = vi.spyOn(bridge, "accountProfileModels")
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(catalog("stale")); }))
    .mockResolvedValue(catalog("fresh"));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  expect(combo("Model for session 1").disabled).toBe(true);
  choose("Account for session 1", "other");
  await settle();
  release();
  await settle();
  const model = choices("Model for session 1");
  expect(model.map(option => option.dataset.value)).toEqual(["", "fresh"]);
  model[1].click();
  const reuse = card(ready).querySelector<HTMLButtonElement>(".provider-reuse")!;
  reuse.click();
  expect(combo("Model for session 1")).toBeNull();
  reuse.click();
  expect(combo("Account for session 1").textContent).toBe("Automatic at launch");
  expect(combo("Model for session 1")).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
  expect(review().disabled).toBe(false);
});

it("requires a fresh choice on profile replacement and never downgrades an explicit model on a failed read", async () => {
  const read = vi.spyOn(bridge, "accountProfileModels").mockResolvedValue(catalog("current"));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  await settle();
  choose("Model for session 1", "current");
  modelProfiles(2, "replacement");
  expect(review().disabled).toBe(true);
  await settle();
  expect(combo("Model for session 1").textContent).toContain("current (unavailable)");
  expect(review().disabled).toBe(true);
  const dropdown = combo("Model for session 1");
  dropdown.click();
  dropdown.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  expect(dropdown.getAttribute("aria-expanded")).toBe("false");
  expect(dropdown.textContent).toContain("current (unavailable)");
  expect(review().disabled).toBe(true);
  choose("Model for session 1", "current");
  expect(review().disabled).toBe(false);
  read.mockRejectedValueOnce(new Error("/private/failure"));
  modelProfiles(3, "replacement", true, "updated");
  await settle();
  expect(review().disabled).toBe(true);
  expect(card(ready).textContent).not.toContain("/private/");
  review().click();
  expect(requests()).toHaveLength(1);
  choose("Model for session 1", "");
  expect(review().disabled).toBe(false);
  modelProfiles(4, "replacement", false);
  expect(read).toHaveBeenCalledTimes(3);
  expect(combo("Model for session 1").disabled).toBe(true);
  expect(card(ready).textContent).toContain("Models are unavailable for this account.");
});

it("keeps a removed model visible until explicitly cleared, even if an unavailable catalog lists it", async () => {
  const read = vi.spyOn(bridge, "accountProfileModels").mockResolvedValue(catalog("retired"));
  await setup();
  modelProfiles();
  choose("Account for session 1", "work");
  await settle();
  choose("Model for session 1", "retired");
  read.mockResolvedValue(catalog("replacement"));
  modelProfiles(2, "same", true, "updated");
  await settle();
  expect(review().disabled).toBe(true);
  expect(combo("Model for session 1").textContent).toContain("retired (unavailable)");
  read.mockResolvedValue({ ...catalog("retired"), catalog_unavailable: true });
  modelProfiles(3, "same", true, "changed-again");
  await settle();
  expect(review().disabled).toBe(true);
  const options = choices("Model for session 1");
  expect(options.filter(row => row.getAttribute("aria-disabled") !== "true").map(row => row.dataset.value)).toEqual([""]);
  options[0].click();
  expect(review().disabled).toBe(false);
  ipc.registry.mockResolvedValueOnce(inventory(running));
  review().click();
  await settle();
  expect(requests()[1].request.targets[0]).toStrictEqual({ agent: "codex", computer: "", account: "work" });
});

it("rechecks the model, profile and peer at submission without forwarding the catalog", async () => {
  await setup();
  modelProfiles();
  const row = { agent: "codex", computer: "mac", machine: mac, folder: "/project", account: "work", model: "a" } as const;
  const source = providerModelSource(row)!;
  const choices = new Map([["a", "A"], ["../model", "Invalid"]]);
  const known = [{ key: source.key, choices }];
  expect(checkedTargets([row], 1, known)).toStrictEqual([row]);
  expect(checkedTargets([row], 1)).toBeUndefined();
  for (const model of ["", "../model", "unknown", "a\n"])
    expect(checkedTargets([{ ...row, model }], 1, known)).toBeUndefined();
  expect(checkedTargets([{ ...row, account: undefined }], 1, known)).toBeUndefined();
  expect(checkedTargets([{ agent: "codex", computer: "", account: "work", model: "a" }], 1, known)).toBeUndefined();
  modelProfiles(2);
  expect(checkedTargets([row], 1, known)).toStrictEqual([row]);
  modelProfiles(3, "same", true, "changed");
  expect(checkedTargets([row], 1, known)).toBeUndefined();
  peer("mac", { machine_id: other });
  expect(providerModelSource(row)).toBeUndefined();
  expect(checkedTargets([row], 1, known)).toBeUndefined();
});

it("reviews a mixed setup in slot order with a shared folder per peer and explicit profile IDs only", async () => {
  await setup();
  expect(action(card(ready), "Enable…")).toBeUndefined();
  expect(card(ready).querySelectorAll("[role=combobox]")).toHaveLength(9);
  choose("Agent for session 1", "claude");
  const local = choices("Account for session 1");
  expect(local.map(option => option.dataset.value)).toEqual(["", "native-claude"]);
  local[1].click();
  choose("Computer for session 2", "mac/" + mac);
  choose("Computer for session 3", "mac/" + mac);
  choose("Agent for session 3", "claude");
  await settle();
  expect(bridge.accountFiltersView).toHaveBeenLastCalledWith(true, ["", "mac"]);
  const remote = choices("Account for session 2");
  expect(remote.map(option => option.dataset.value)).toEqual(["", "work"]);
  remote[1].click();
  expect(card(ready).querySelectorAll("input")).toHaveLength(1);
  expect(card(ready).textContent).toContain("confirmed host key");
  expect(review().disabled).toBe(true);
  path("/invalid/../folder");
  expect(review().disabled).toBe(true);
  path("/projects/example");
  expect(review().disabled).toBe(false);
  const placements = [
    { agent: "claude", computer: "" }, { agent: "codex", computer: "mac" }, { agent: "claude", computer: "mac" },
  ] as const;
  const configured = { ...running, session: { ...running.session, placements } };
  ipc.registry.mockResolvedValueOnce(inventory(configured));
  review().click();
  await settle();
  const folder = { machine: mac, folder: "/projects/example" };
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, { ...pin("enable", ready), targets: [
    { ...placements[0], account: "native-claude" }, { ...placements[1], ...folder, account: "work" },
    { ...placements[2], ...folder },
  ] }]);
  expect(JSON.stringify(requests()[1].request.targets)).toBe(JSON.stringify([
    { ...placements[0], account: "native-claude" }, { ...placements[1], account: "work", ...folder },
    { ...placements[2], ...folder },
  ]));
  expect(ipc.views).not.toHaveBeenCalled();
  search("Claude sessions");
  expand(configured);
  expect([...card(configured).querySelectorAll(".provider-placements li")].map(node => node.textContent))
    .toEqual(["Claude on this computer", "Codex on mac", "Claude on mac"]);
  expect(card(configured).textContent).not.toContain(folder.folder);
  expect(card(configured).textContent).toContain("Finish disabling");
  expect(card(configured).querySelector("input")).toBeNull();
});

it("asks native review to pick two individual local folders and one shared folder without accepting paths", async () => {
  await setup(false, 4);
  choose("Agent for session 1", "claude");
  choose("Account for session 1", "native-claude");
  expect(card(ready).textContent).toContain("choose the local folder in the next step");
  for (const index of [1, 4]) {
    expect(separate(index).getAttribute("aria-checked")).toBe("false");
    separate(index).click();
    expect(separate(index).getAttribute("aria-checked")).toBe("true");
  }
  expect(card(ready).textContent).toContain("choose the local folders in the next step");
  expect(card(ready).querySelector("input")).toBeNull();
  ipc.registry.mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  const local = { agent: "codex", computer: "" };
  expect(requests()[1].request.targets).toStrictEqual([
    { agent: "claude", computer: "", account: "native-claude", separateFolder: true },
    local, local, { ...local, separateFolder: true },
  ]);
});

it("requires every separate remote path and shares only the default path across the other slots", async () => {
  await setup(false, 4);
  for (const n of [1, 2, 3, 4]) choose("Computer for session " + n, "mac/" + mac);
  await settle();
  choose("Account for session 1", "work");
  path("/shared");
  separate(1).click();
  separate(3).click();
  expect(folder().value).toBe("/shared");
  expect(folder(1).value).toBe("");
  expect(review().disabled).toBe(true);
  path("/work/one", 1);
  path("/work/../missing", 3);
  expect(folder(3).getAttribute("aria-invalid")).toBe("true");
  expect(review().disabled).toBe(true);
  path("/work/three", 3);
  expect(review().disabled).toBe(false);
  path("/shared/changed");
  expect(folder(1).value).toBe("/work/one");
  expect(folder(3).value).toBe("/work/three");
  ipc.registry.mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  const remote = { agent: "codex", computer: "mac", machine: mac };
  const shared = { ...remote, folder: "/shared/changed" };
  expect(requests()[1].request.targets).toStrictEqual([
    { ...remote, folder: "/work/one", separateFolder: true, account: "work" }, shared,
    { ...remote, folder: "/work/three", separateFolder: true }, shared,
  ]);
});

it("drops retired paths when switching folder modes, machines or agents", async () => {
  await setup();
  choose("Computer for session 1", "mac/" + mac);
  path("/old/shared");
  separate(1).click();
  expect(folder()).toBeNull();
  path("/old/private", 1);
  expect(review().disabled).toBe(false);
  separate(1).click();
  expect(folder().value).toBe("");
  expect(review().disabled).toBe(true);
  separate(1).click();
  expect(folder(1).value).toBe("");
  path("/old/agent", 1);
  choose("Agent for session 1", "claude");
  expect(folder(1).value).toBe("");
  path("/old/computer", 1);
  const stale = folder(1);
  peer("mac", { machine_id: other });
  expect(folder(1)).toBeNull();
  expect(review().disabled).toBe(true);
  choose("Computer for session 1", "mac/" + other);
  document.body.append(stale);
  stale.dispatchEvent(new Event("input", { bubbles: true }));
  expect(folder(1).value).toBe("");
  expect(review().disabled).toBe(true);
  path("/new/computer", 1);
  choose("Computer for session 1", "");
  expect(folder(1)).toBeNull();
  expect(review().disabled).toBe(false);
  ipc.registry.mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  expect(requests()[1].request.targets[0]).toStrictEqual({ agent: "claude", computer: "", separateFolder: true });
});

it("rejects contradictory folder flags, stale peers and disagreeing shared paths in any slot order", async () => {
  await setup();
  peer("mirror");
  const remote = { agent: "codex", computer: "mac", machine: mac, folder: "/shared" } as const;
  const separate = { ...remote, separateFolder: true, folder: "/other" } as const;
  for (const invalid of [
    { ...separate, computer: "", machine: undefined }, { agent: "codex", computer: "", separateFolder: true, folder: "/local" },
    { ...separate, machine: other }, { ...separate, computer: "mirror" },
    { ...separate, folder: "/project/" }, { agent: "claude", computer: "mac", machine: mac, separateFolder: true },
    { ...separate, folder: "/project/a\u00a0b" },
    { ...separate, separateFolder: false }, { ...separate, separateFolder: "true" }, { ...separate, separateFolder: null },
    { ...remote, separateFolder: undefined }, { ...remote, folder: "/other" },
  ]) {
    const bad = invalid as SessionTarget;
    expect(checkedTargets([bad, separate, remote], 3)).toBeUndefined();
    expect(checkedTargets([remote, separate, bad], 3)).toBeUndefined();
  }
});

it("keeps the third slot's account label in sync with the approval when a remote folder changes", async () => {
  await setup(true);
  choose("Computer for session 1", "mac/" + mac);
  await settle();
  choose("Agent for session 3", "claude");
  await settle();
  choose("Account for session 3", "review");
  expect(combo("Account for session 3").textContent).toBe("Ревью (review)");
  expect(review().disabled).toBe(true);
  path("/project");
  expect(combo("Account for session 3").textContent).toBe("Ревью (review)");
  ipc.registry.mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  expect(requests()[1].request.targets[2]).toEqual({ agent: "claude", computer: "", account: "review" });
});

it("offers only connected session hosts and fences replaced machines, closed editors and diagnostics", async () => {
  peer("unhealthy", { ok: false });
  peer("console", { local_sessions: false });
  peer("missing-id", { machine_id: undefined });
  peer("unsupported", { platform: "windows" });
  peer("offline", {}, "offline");
  peer("legacy", {}, "polled");
  peer("reconnecting", {}, "reconnecting");
  peer("invalid alias");
  await setup();
  const peers = choices("Computer for session 1");
  expect(peers.map(option => option.dataset.value)).toEqual(["", "mac/" + mac]);
  peers[1].click();
  path("/example");
  expect(review().disabled).toBe(false);
  peer("mac", {}, "reconnecting");
  expect(review().disabled).toBe(true);
  peer("mac");
  expect(review().disabled).toBe(false);
  peer("mac", { machine_id: other });
  expect(review().disabled).toBe(true);
  expect(card(ready).textContent).toContain("offline or has changed");
  choose("Computer for session 1", "mac/" + other);
  expect(card(ready).querySelector<HTMLInputElement>("input")!.value).toBe("");
  expect(review().disabled).toBe(true);
  path("/example-2");
  setExtensionsPaused(true);
  expect(review().disabled).toBe(true);
  setExtensionsPaused(false);
  const detached = review();
  action(card(ready), "Cancel").click();
  document.body.append(detached);
  detached.click();
  expect(action(card(ready), "Enable…")).toBeTruthy();
  expect(card(ready).querySelector("input")).toBeNull();
  expect(requests()).toEqual([{ request: { op: "list" } }]);
});

it("never substitutes automatic selection for a missing account or a stale remote folder", async () => {
  await setup();
  for (const index of [1, 2, 3]) choose("Computer for session " + index, "mac/" + mac);
  await settle();
  expect(card(ready).textContent).not.toContain("local folder in the next step");
  choose("Account for session 1", "work");
  path("/example");
  expect(review().disabled).toBe(false);
  setAccountsPage(emptyAccounts());
  expect(combo("Account for session 1").textContent).toContain("work (unavailable)");
  expect(review().disabled).toBe(true);
  choose("Account for session 1", "");
  expect(review().disabled).toBe(false);
  expand(ready);
  expand(ready);
  action(card(ready), "Choose agents and computers").click();
  choose("Computer for session 1", "mac/" + mac);
  expect(card(ready).querySelector<HTMLInputElement>("input")!.value).toBe("");
  expect(review().disabled).toBe(true);
  expect(requests()).toEqual([{ request: { op: "list" } }]);
});

it("rechecks custom choices, keeps failed destination reviews editable and never changes other operations", async () => {
  await setup();
  choose("Agent for session 1", "claude");
  choose("Account for session 1", "native-claude");
  choose("Agent for session 1", "codex");
  expect(combo("Account for session 1").textContent).toContain("Automatic at launch");
  ipc.registry.mockRejectedValueOnce("destination").mockResolvedValueOnce(inventory(ready));
  review().click();
  await settle();
  expect(group().querySelector("[role=alert]")?.textContent).toContain("selected computers, folders and sessions");
  expect(ipc.servers).not.toHaveBeenCalled();
  const entry = providerRegistry.inventory()!.providers[0];
  const local = { agent: "codex", computer: "" } as const;
  const remote = { agent: "claude", computer: "mac", machine: mac, folder: "/example" } as const;
  expect(checkedTargets([local, remote], 2)).toEqual([local, remote]);
  for (const bad of [{ ...remote, folder: "/other" }, { ...remote, machine: other }, { ...local, folder: "/x" },
    { ...local, account: "work" }, { ...remote, account: "other/path" }]) {
    expect(providerRegistry.change("enable", entry, [local, remote, bad])).toBeUndefined();
  }
  expect(providerRegistry.change("enable", entry, [local])).toBeUndefined();
  expect(providerRegistry.change("remove", entry, [local, local, local])).toBeUndefined();
  expect(requests()).toHaveLength(3);
  expect(requests()[1].request.targets).toEqual([local, local, local]);
  expect(requests()[2].request).toEqual({ op: "list" });
  for (const folder of ["/", "", "a", "/a/", "/a//b", "/a/..", "/a/.", "/b ", "/a\u202ed", "/a\0", "/" + "я".repeat(512)])
    expect(validRemoteFolder(folder)).toBe(false);
  expect(validRemoteFolder("/a" + "я".repeat(511))).toBe(true);
});

it.each([
  ["enable", ready, "enrolling", "invalid", "Setup stopped"],
  ["enable", ready, "enrolling", "settings_unsupported", "does not support one of the requested settings"],
  ["disable", running, "closing", "unavailable", "New work has stopped"],
] as const)("reconciles one lost %s reply after a second owner disconnects without repeating the write",
  async (op, initial, phase, error, message) => {
    const placements = [
      { agent: "codex", computer: "" }, { agent: "claude", computer: "mac" }, { agent: "codex", computer: "" },
    ] as const;
    const changed = { ...ended, session: { ...ended.session, phase, placements } };
    let publish!: () => void;
    ipc.registry.mockResolvedValueOnce(inventory(initial)).mockRejectedValueOnce(error)
      .mockImplementationOnce(() => new Promise(resolve => { publish = () => resolve(inventory(changed)); }))
      .mockResolvedValueOnce(inventory(ended));
    mount(ExtensionsSection);
    await settle();
    const item = providerRegistry.inventory()!.providers[0];
    peer("mac");
    const targets = [{ ...placements[0] }, { ...placements[1], machine: mac, folder: "/example" }, { ...placements[2] }];
    const operation = providerRegistry.change(op, item, op === "enable" ? targets : undefined);
    await settle();
    expect(providerRegistry.pending()).toBe(op);
    await providerRegistry.change(op, item);
    expect(requests()).toHaveLength(3);
    publish();
    await operation;
    expect(group().querySelector("[role=alert]")?.textContent).toContain(message);
    expect(providerRegistry.inventory()?.providers).toEqual([changed]);
    expect(action(card(changed), "Enable…")).toBeUndefined();
    expect(providerRegistry.change(op, item)).toBeUndefined();
    action(card(changed), "Finish disabling").click();
    await settle();
    expect(requests().map(v => v.request)).toEqual([
      { op: "list" }, { ...pin(op, initial), ...(op === "enable" && { targets }) }, { op: "list" }, pin("disable", changed),
    ]);
    expect(providerRegistry.inventory()?.providers).toEqual([ended]);
  });

it("retires the affected pin when both a session change and its fresh read fail", async () => {
  ipc.registry.mockResolvedValueOnce(inventory(running, second)).mockRejectedValueOnce("invalid").mockRejectedValueOnce("unavailable");
  mount(ExtensionsSection);
  await settle();
  await providerRegistry.change("disable", providerRegistry.inventory()!.providers[0]);
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("disable", running), { op: "list" }]);
  expect(providerRegistry.issue()).toBe("unknown");
  expect(providerRegistry.inventory()).toBeUndefined();
  expect(localProviders()).toEqual([second.id]);
});

it("accepts only the ordered redacted placement projection and notices changes", () => {
  const row = { agent: "claude", computer: "mac" } as const;
  const list = (placements: unknown, previous?: ReturnType<typeof providerInventory>) =>
    providerInventory({ available: true, providers: [{ ...running, session: { ...running.session, targets: 1, placements } }] }, previous);
  const previous = list([row])!;
  expect(list([{ ...row, agent: "kimi" }])).toBeUndefined();
  expect(list([{ ...row, agent: "kimi", name: "kimi/test/reviewer" }])).toBeDefined();
  expect(list([row], previous)?.providers[0]).toBe(previous.providers[0]);
  expect(list([{ ...row, computer: "" }], previous)?.providers[0]).not.toBe(previous.providers[0]);
  for (const value of [null, [], [row, row], [null], [{ ...row, agent: "unknown" }], [{ ...row, computer: "/etc" }],
    [{ ...row, folder: "/example" }], [{ ...row, separateFolder: true }], [{ ...row, account: "remote" }], [{ ...row, machine: mac }]])
    expect(list(value)).toBeUndefined();
  expect(providerInventory(inventory({ ...ready, session: { ...ready.session, placements: [row, row, row] } }))).toBeUndefined();
});

it("refreshes a busy revocation without repeating the old write", async () => {
  const closing = { ...ended, session: { ...ended.session, phase: "closing" } } as const;
  ipc.registry.mockResolvedValueOnce(inventory(running)).mockRejectedValueOnce("busy")
    .mockResolvedValueOnce(inventory(closing));
  mount(ExtensionsSection);
  await settle();
  await providerRegistry.change("disable", providerRegistry.inventory()!.providers[0]);
  expect(providerRegistry.inventory()?.providers).toEqual([closing]);
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("disable", running), { op: "list" }]);
});

it.each(["enrolling", "expired"] as const)("lets %s session access close even without the runtime", async phase => {
  const item = { ...ended, session: { ...ended.session, phase } };
  ipc.registry.mockResolvedValueOnce({ available: false, reason: "runtime", providers: [item] })
    .mockResolvedValueOnce(inventory(ended));
  mount(ExtensionsSection);
  await settle();
  expand(item);
  expect(action(card(item), "Open")).toBeUndefined();
  expect(action(card(item), "Remove…")).toBeUndefined();
  expect(action(card(item), "Enable…")).toBeUndefined();
  action(card(item), "Finish disabling").click();
  await settle();
  expect(action(card(item), "Remove…")).toBeTruthy();
  expect(requests()).toEqual([{ request: { op: "list" } }, { request: pin("disable", item) }]);
});

it("displays the provider's limit without sending it for enable or renewal", async () => {
  const disabled = { ...ready, session: { ...ready.session, operationLimit: 1 } };
  const enabled = { ...running, session: { ...running.session, operationLimit: 1 } };
  const partial = { ...renewing, session: { ...renewing.session, operationLimit: 1 } };
  ipc.registry.mockResolvedValueOnce(inventory(disabled)).mockResolvedValueOnce(inventory(enabled))
    .mockResolvedValueOnce(inventory(partial));
  mount(ExtensionsSection);
  await settle();
  expand(disabled);
  expect(card(disabled).textContent).toContain("combined limit for launches and messages is 1.");
  action(card(disabled), "Enable…").click();
  await settle();
  action(card(enabled), "Extend access…").click();
  await settle();
  expand(partial);
  expect(card(partial).textContent).toContain("combined limit for launches and messages is 1.");
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("enable", disabled), pin("renew", enabled)]);
});

it("extends only the deadline after native review and never submits destinations, approval or time", async () => {
  const item = { ...running, session: { ...running.session, operationLimit: 10_000, resultTextBytes: 384, placements: [
    { agent: "codex", computer: "" }, { agent: "claude", computer: "studio" },
    { agent: "kimi", computer: "studio", name: "kimi/reviewer" },
  ] } } as const;
  const extended = { ...item, session: { ...item.session, expires: renewing.session.renewUntil } };
  ipc.registry.mockResolvedValueOnce(inventory(item, second)).mockResolvedValueOnce(inventory(item, second))
    .mockResolvedValueOnce(inventory(extended, second));
  mount(ExtensionsSection);
  await settle();
  const original = providerRegistry.inventory()!.providers[0];
  const button = action(card(item), "Extend access…");
  expect(document.getElementById(button.getAttribute("aria-describedby")!)?.textContent).toContain("Expires");
  expect(action(card(second), "Extend access…")).toBeUndefined();
  expect(providerRegistry.change("renew", original, [])).toBeUndefined();
  expect(providerRegistry.change("renew", providerRegistry.inventory()!.providers[1])).toBeUndefined();
  setExtensionsPaused(true);
  expect(button.disabled).toBe(true);
  expect(providerRegistry.change("renew", original)).toBeUndefined();
  setExtensionsPaused(false);
  button.click();
  expect(button.disabled).toBe(true);
  await settle();
  expect(providerRegistry.inventory()?.providers[0]).toBe(original);
  button.click();
  await settle();
  expect(providerRegistry.inventory()?.providers[0]).toEqual(extended);
  expect(providerRegistry.change("renew", original)).toBeUndefined();
  document.body.appendChild(button).click();
  expand(extended);
  expect(card(extended).textContent).toContain("combined limit for launches and messages is 10000");
  expect(card(extended).textContent).toContain("kimi/reviewer");
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", item), pin("renew", item)]);
});

it("retires the old renewal control if only the operation limit changes during a review", async () => {
  const updated = { ...running, session: { ...running.session, operationLimit: 512 } };
  ipc.registry.mockResolvedValueOnce(inventory(running)).mockRejectedValueOnce("unavailable")
    .mockResolvedValueOnce(inventory(updated));
  mount(ExtensionsSection);
  await settle();
  const old = providerRegistry.inventory()!.providers[0];
  const button = action(card(running), "Extend access…");
  button.click();
  await settle();
  expect(group().textContent).toContain("Check the refreshed access status");
  expect(group().textContent).not.toContain("The current deadline still applies");
  expand(updated);
  expect(card(updated).textContent).toContain("combined limit for launches and messages is 512");
  expect(providerRegistry.change("renew", old)).toBeUndefined();
  document.body.appendChild(button).click();
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), { op: "list" }]);
});

it.each([running, renewing])("shows a preflight error only when the old deadline is still active, %j", async next => {
  ipc.registry.mockResolvedValueOnce(inventory(running)).mockRejectedValueOnce("unavailable")
    .mockResolvedValueOnce(inventory(next));
  mount(ExtensionsSection);
  await settle();
  action(card(running), "Extend access…").click();
  await settle();
  expect(group().textContent).toContain(next === running ? "The current deadline still applies" : "New work is paused");
  expect(group().textContent).not.toContain("Local providers are unavailable on this computer");
  expect(action(card(next), "Disable").disabled).toBe(false);
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), { op: "list" }]);
});

it("checks an interrupted extension once and waits for an explicit finish on the same installation", async () => {
  const extended = { ...running, session: { ...running.session, expires: renewing.session.renewUntil } };
  ipc.registry.mockResolvedValueOnce(inventory(running, second)).mockRejectedValueOnce("unknown")
    .mockResolvedValueOnce(inventory(renewing, second)).mockResolvedValueOnce(inventory(extended, second));
  mount(ExtensionsSection);
  await settle();
  action(card(running), "Extend access…").click();
  await settle();
  expect(localProviders()).toEqual([second.id]);
  expect(group().textContent).toContain("Check the refreshed access status");
  expect(card(renewing).textContent).toContain("Access extension incomplete");
  expect(card(renewing).querySelector("[role=alert]")?.textContent).toContain("New work is paused");
  expect(action(card(renewing), "Disable").disabled).toBe(false);
  for (const label of ["Enable…", "Remove…", "Open", "Extend access…"])
    expect(action(card(renewing), label)).toBeUndefined();
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), { op: "list" }]);
  action(card(renewing), "Finish extension…").click();
  await settle();
  expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), { op: "list" }, pin("renew", renewing)]);
  expect(providerRegistry.inventory()?.providers[0]).toEqual(extended);
  expect(action(card(extended), "Open").disabled).toBe(false);
  expect(action(card(extended), "Finish extension…")).toBeUndefined();
});

it.each([["settings_unsupported", "does not support extending access"], ["stale", "Refresh and review it again"]])(
  "reports %s on extension and permits disabling a pending grant without a runtime", async (error, hint) => {
    ipc.registry.mockResolvedValueOnce(inventory(renewing)).mockRejectedValueOnce(error)
      .mockResolvedValueOnce({ available: false, reason: "runtime", providers: [renewing] })
      .mockResolvedValueOnce(inventory(ended));
    mount(ExtensionsSection);
    await settle();
    action(card(renewing), "Finish extension…").click();
    await settle();
    expect(group().textContent).toContain(hint);
    expect(action(card(renewing), "Finish extension…").disabled).toBe(true);
    setExtensionsPaused(true);
    action(card(renewing), "Disable").click();
    await settle();
    expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", renewing), { op: "list" }, pin("disable", renewing)]);
    expect(action(card(ended), "Finish extension…")).toBeUndefined();
    expect(providerRegistry.change("renew", providerRegistry.inventory()!.providers[0])).toBeUndefined();
  });

it("replaces the expiration timer only after all computers confirm the new deadline", async () => {
  vi.useFakeTimers();
  try {
    vi.setSystemTime((running.session.expires - 2) * 1000);
    const extended = { ...running, session: { ...running.session, expires: renewing.session.renewUntil } };
    const expired = { ...ended, session: { ...extended.session, phase: "expired" } } as const;
    ipc.registry.mockResolvedValueOnce(inventory(running)).mockResolvedValueOnce(inventory(renewing))
      .mockResolvedValueOnce(inventory(extended)).mockResolvedValueOnce(inventory(expired));
    mount(ExtensionsSection);
    await settle();
    action(card(running), "Extend access…").click();
    await settle();
    expect(providerRegistry.issue()).toBeUndefined();
    expect(action(card(renewing), "Disable").disabled).toBe(false);
    action(card(renewing), "Finish extension…").click();
    await settle();
    await vi.advanceTimersByTimeAsync(2000);
    expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), pin("renew", renewing)]);
    expect(localProviders()).toEqual([running.id]);
    await vi.advanceTimersByTimeAsync(3_600_000);
    expect(requests().map(v => v.request)).toEqual([{ op: "list" }, pin("renew", running), pin("renew", renewing), { op: "list" }]);
    expect(action(card(expired), "Extend access…")).toBeUndefined();
    expect(localProviders()).toEqual([]);
  } finally { vi.useRealTimers(); }
});

it("uses the original deadline to stop retries but keeps Disable available while some grants may be extended", async () => {
  vi.useFakeTimers();
  try {
    vi.setSystemTime((renewing.session.expires - 2) * 1000);
    ipc.registry.mockResolvedValueOnce(inventory(renewing)).mockResolvedValueOnce(inventory(renewing))
      .mockResolvedValueOnce(inventory(ended));
    mount(ExtensionsSection);
    await settle();
    expect(action(card(renewing), "Finish extension…")).toBeTruthy();
    await vi.advanceTimersByTimeAsync(2000);
    expect(action(card(renewing), "Finish extension…")).toBeUndefined();
    expect(card(renewing).textContent).toContain("The original deadline has passed");
    expect(providerRegistry.change("renew", providerRegistry.inventory()!.providers[0])).toBeUndefined();
    action(card(renewing), "Disable").click();
    await settle();
    expect(requests().map(v => v.request)).toEqual([{ op: "list" }, { op: "list" }, pin("disable", renewing)]);
  } finally { vi.useRealTimers(); }
});

it("accepts a proposed deadline only for a disabled, partially extended installation", () => {
  const { expires, renewUntil } = renewing.session;
  const list = (change: object, enabled = false) => providerInventory({ available: true, providers: [
    { ...renewing, enabled, session: { ...renewing.session, ...change } },
  ] });
  const previous = list({})!;
  expect(previous.providers).toEqual([renewing]);
  expect(list({}, true)).toBeUndefined();
  expect(list({ phase: "active" }, true)).toBeUndefined();
  expect(list({ phase: "ended" })).toBeUndefined();
  expect(list({ expires: null })).toBeUndefined();
  expect(list({ approved: true })).toBeUndefined();
  for (const value of [undefined, null, expires, expires - 1, renewUntil + 0.5, expires + 86401, String(renewUntil)])
    expect(list({ renewUntil: value })).toBeUndefined();
  expect(providerInventory(inventory(renewing), previous)?.providers[0]).toBe(previous.providers[0]);
  const changed = { ...renewing, session: { ...renewing.session, renewUntil: renewUntil + 1 } };
  expect(providerInventory(inventory(changed), previous)?.providers[0]).not.toBe(previous.providers[0]);
});

it("rechecks the native inventory once at expiry and retires the open page without a write", async () => {
  vi.useFakeTimers();
  try {
    vi.setSystemTime((running.session.expires - 2) * 1000);
    const expired = { ...ended, session: { ...ended.session, phase: "expired" } } as const;
    ipc.registry.mockResolvedValueOnce(inventory(running)).mockResolvedValueOnce(inventory(expired));
    mount(ExtensionsSection);
    await settle();
    action(card(running), "Open").click();
    const root = mount(ProviderPage);
    await vi.advanceTimersByTimeAsync(1999);
    expect(root.querySelector("header")).toBeTruthy();
    expect(ipc.registry).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(root.querySelector("header")).toBeNull();
    expect(card(expired).textContent).toContain("Access expired");
    expect(action(card(expired), "Finish disabling")).toBeTruthy();
    expect(requests()).toEqual([{ request: { op: "list" } }, { request: { op: "list" } }]);
  } finally { vi.useRealTimers(); }
});

it("keeps an unreadable session log visible and read-only without hiding other installations", async () => {
  const unavailable = { ...ready, session: { ...ready.session, phase: "unavailable" } } as const;
  ipc.registry.mockResolvedValueOnce(inventory(unavailable, second));
  mount(ExtensionsSection);
  await settle();
  expand(unavailable);
  const row = card(unavailable);
  expect(row.querySelector(".extension-status")?.textContent).toBe("Access unverified");
  expect(row.querySelector("[role=alert]")?.textContent).toContain("may still have access");
  expect(row.textContent).toContain("hgs extension provider access --json");
  expect(row.textContent).toContain("hgs extension provider suspend --json");
  expect(row.querySelectorAll("button:not(.extension-disclosure)")).toHaveLength(0);
  const entry = providerRegistry.inventory()!.providers[0];
  for (const op of ["enable", "disable", "remove"] as const) expect(providerRegistry.change(op, entry)).toBeUndefined();
  expect(localProviders()).toEqual([second.id]);
  expect(action(card(second), "Open").disabled).toBe(false);
  expect(requests()).toEqual([{ request: { op: "list" } }]);
  expect(providerInventory(inventory({ ...unavailable, enabled: true }))).toBeUndefined();
  expect(providerInventory(inventory({ ...unavailable, session: { ...unavailable.session, expires: 10 } }))).toBeUndefined();
});

it("validates the session projection and refuses extra fields, contradictory state and invalid limits", () => {
  const list = (session: unknown, enabled = true) => providerInventory({ available: true, providers: [{ ...active, enabled, session }] });
  const previous = list(running.session)!;
  expect(previous.providers).toEqual([running]);
  expect(providerInventory(inventory(running), previous)?.providers[0]).toBe(previous.providers[0]);
  for (const change of [{ phase: "ready" }, { phase: "other" }, { targets: 0 }, { targets: 17 }, { targets: 1.5 },
    { expires: -1 }, { expires: 0 }, { expires: null }, { expires: "0" }, { expires: Infinity }, { folder: "private" }])
    expect(list({ ...running.session, ...change })).toBeUndefined();
  for (const value of [undefined, null, {}, [], running.session, { ...ready.session, expires: 1 }])
    expect(list(value, false)).toBeUndefined();
});

it("validates the combined operation limit and retires a changed approval", () => {
  const list = (operationLimit: unknown) => ({ available: true, providers: [
    { ...running, session: { ...running.session, operationLimit } },
  ] });
  const previous = providerInventory(inventory(running))!;
  expect(providerInventory(list(128))?.providers[0]).toStrictEqual(running);
  expect(providerInventory(list(128), previous)?.providers[0]).toBe(previous.providers[0]);
  for (const limit of [1, 127, 129, 10_000]) {
    const changed = providerInventory(list(limit), previous)!;
    expect(changed.providers[0].session?.operationLimit).toBe(limit);
    expect(sameInstallation(previous.providers[0], changed.providers[0])).toBe(false);
    expect(providerInventory(list(limit), changed)?.providers[0]).toBe(changed.providers[0]);
    expect(providerInventory(inventory(running), changed)?.providers[0]).toStrictEqual(running);
  }
  for (const value of [undefined, null, false, true, 0, -1, 1.5, 10_001, Infinity, NaN, "128", [10], {}])
    expect(providerInventory(list(value))).toBeUndefined();
  const session = { ...running.session, operationLimit: 2, extra: true };
  expect(providerInventory(inventory({ ...running, session }))).toBeUndefined();
  expect(providerInventory({ available: true, providers: [{ ...active, operationLimit: 2 }] })).toBeUndefined();
});

it("accepts only the advertised result note limit and refreshes the installed scope when it changes", () => {
  const notes = { ...running, session: { ...running.session, resultTextBytes: 384 } } as const;
  const previous = providerInventory(inventory(running))!;
  const changed = providerInventory(inventory(notes), previous)!;
  expect(changed.providers[0]).toStrictEqual(notes);
  expect(changed.providers[0]).not.toBe(previous.providers[0]);
  expect(sameInstallation(previous.providers[0], changed.providers[0])).toBe(false);
  expect(providerInventory(inventory(notes), changed)?.providers[0]).toBe(changed.providers[0]);
  expect(providerInventory(inventory(running), changed)?.providers[0]).toStrictEqual(running);
  for (const resultTextBytes of [undefined, null, false, 0, 1, 383, 385, "384", {}]) {
    const session = { ...running.session, resultTextBytes };
    expect(providerInventory({ available: true, providers: [{ ...running, session }] })).toBeUndefined();
  }
  expect(providerInventory({ available: true, providers: [{ ...active, resultTextBytes: 384 }] })).toBeUndefined();
  const session = { ...notes.session, resultText: "private" };
  expect(providerInventory(inventory({ ...notes, session }))).toBeUndefined();
});

it("accepts only the session document limit and retires a changed approval", () => {
  const docs = { ...running, session: { ...running.session, documentBytes: 65_536 } } as const;
  const previous = providerInventory(inventory(running))!;
  const changed = providerInventory(inventory(docs), previous)!;
  expect(changed.providers[0]).toStrictEqual(docs);
  expect(sameInstallation(previous.providers[0], changed.providers[0])).toBe(false);
  expect(providerInventory(inventory(docs), changed)?.providers[0]).toBe(changed.providers[0]);
  expect(providerInventory(inventory(running), changed)?.providers[0]).toStrictEqual(running);
  for (const documentBytes of [undefined, null, false, 0, 384, 65_535, 65_536.5, 65_537, "65536", {}]) {
    const session = { ...running.session, documentBytes, resultTextBytes: 384 };
    expect(providerInventory({ available: true, providers: [{ ...running, session }] })).toBeUndefined();
  }
  expect(providerInventory({ available: true, providers: [{ ...active, documentBytes: 65_536 }] })).toBeUndefined();
  const session = { ...docs.session, document: "private" };
  expect(providerInventory(inventory({ ...docs, session }))).toBeUndefined();
});

it("requires the exact interrupt version and retires a changed approval", () => {
  const item = { ...running, session: { ...running.session, interrupt: 1 } } as const;
  const previous = providerInventory(inventory(running))!;
  const changed = providerInventory(inventory(item), previous)!;
  expect(changed.providers[0]).toStrictEqual(item);
  expect(sameInstallation(previous.providers[0], changed.providers[0])).toBe(false);
  expect(providerInventory(inventory(item), changed)?.providers[0]).toBe(changed.providers[0]);
  expect(providerInventory(inventory(running), changed)?.providers[0]).toStrictEqual(running);
  for (const interrupt of [undefined, null, false, true, 0, 1.5, 2, "1", [1], {}]) {
    const session = { ...running.session, interrupt };
    expect(providerInventory({ available: true, providers: [{ ...running, session }] })).toBeUndefined();
  }
  expect(providerInventory({ available: true, providers: [{ ...active, interrupt: 1 }] })).toBeUndefined();
});

it("keeps all sixteen slots in approval order while bounding the number of owners", () => {
  const plan = Array.from({ length: 16 }, (_, i) =>
    ({ agent: i % 2 ? "claude" as const : "codex" as const, computer: "" }));
  expect(checkedTargets(plan, 16)).toEqual(plan);
  expect(checkedTargets([...plan, plan[0]], 17)).toBeUndefined();
  const session = { ...running.session, targets: 16, placements: plan };
  expect(providerInventory(inventory({ ...running, session }))?.providers[0].session).toEqual(session);
  const placements = plan.map((slot, i) => ({ ...slot, computer: "node" + i % 5 }));
  expect(providerInventory(inventory({ ...running, session: { ...session, placements } }))).toBeUndefined();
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
  if (code === "store") expect(group().textContent).toContain("hgs extension provider suspend");
  expect(requests()).toEqual([{ request: { op: "list" } }, { request: { op: "add" } }]);
  expect(ipc.views).not.toHaveBeenCalled();
});

it("finds the local console without installing or probing a provider and hides it during diagnostics", async () => {
  ipc.registry.mockResolvedValueOnce(inventory());
  mount(ExtensionsSection);
  await settle();
  search("console");
  expect(group().querySelector(".provider-console")?.textContent).toContain("Connect local console");
  expect(document.querySelector(".catalog-empty")).toBeNull();
  setExtensionsPaused(true);
  expect(document.querySelector(".provider-console")).toBeNull();
  expect(requests()).toEqual([{ request: { op: "list" } }]);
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
