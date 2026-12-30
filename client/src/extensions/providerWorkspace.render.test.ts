// @vitest-environment happy-dom
import { createComponent, createRoot, createSignal, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import * as bridge from "../bridge";
import * as ui from "../store/ui";
import { Rail } from "../ui/components/Rail";
import { ProviderPage, ProviderTab } from "../ui/providers/ProviderScreen";
import type { Session } from "../ui/sessions/types";
import { setExtensionsPaused } from "./diagnostics";
import { providerNames, providerWorkspace } from "./providerWorkspace";
import { workspacePages, workspaceTabs } from "./workspace";

const ipc = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
const provider = "maple.forecast";
const second = "cedar.notes";
const page = { provider, surface: "page", selection: null };
const token = "b".repeat(32);
const view = {
  revision: 1, title: "Weather", rows: [],
  actions: [{ id: "more", label: "More" }, { id: "find", label: "Go", input: "City" }],
};
const row = { computer: "private-host", key: "private-key", runId: "private-run", conversationId: "private-chat" } as Session;
const cleanup: (() => void)[] = [];
const settle = async () => { for (let i = 0; i < 6; i++) await Promise.resolve(); };
const button = (text: string) => [...document.querySelectorAll("button")].find(b => b.textContent === text)!;
const requests = () => ipc.invoke.mock.calls.filter(([name]) => name === "provider_views").map(([, args]) => args.request);

function mount(component: Component) {
  const host = document.body.appendChild(document.createElement("div"));
  cleanup.push(render(() => createComponent(component, {}), host));
  return host;
}

beforeAll(async () => {
  const inDesktop = vi.spyOn(bridge, "inTauri").mockReturnValue(false);
  const discover = () => createRoot(stop => { providerWorkspace.mount(); return stop; });
  discover()();
  expect(requests()).toEqual([]);
  expect(workspacePages.find(p => p.id === "providers")?.visible?.()).toBe(false);
  inDesktop.mockReturnValue(true);
  ipc.invoke.mockResolvedValueOnce({ providers: [provider, second] });
  discover()();
  discover()();
  await settle();
  expect(requests()).toEqual([{ op: "list" }]);
  inDesktop.mockRestore();
  ipc.invoke.mockReset();
});

afterEach(() => {
  for (const stop of cleanup.splice(0)) stop();
  document.body.replaceChildren();
  setExtensionsPaused(false);
  ui.setPage("sessions");
  ui.setDetailTab("activity");
  ui.setSelectedKey(undefined);
  vi.restoreAllMocks();
  ipc.invoke.mockReset();
});

it("admits only bounded lists of distinct publisher-qualified providers", () => {
  expect(providerNames({ providers: ["a.b", "c.d", "e.f", "abc-d.gh-9"] })).toHaveLength(4);
  for (const providers of [undefined, [], [provider, provider], ["A.b"], ["a.b.c"], ["a."], [0],
    ["a".repeat(63) + ".b"], ["a.b", "c.d", "e.f", "g.h", "i.j"]])
    expect(providerNames({ providers })).toEqual([]);
  expect(providerNames({ providers: [provider], path: "other" })).toEqual([]);
});

it("shows only discovered surfaces, closes on pause or selection change, reads only active group projections in the background", () => {
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  const rail = mount(Rail);
  const tab = workspaceTabs.find(t => t.id === "providers")!;
  expect(tab.entry(row).show).toBe(true);
  expect(tab.entry({ ...row, state: "archived" }).show).toBe(false);
  ui.setDetailTab("providers");
  ui.setSelectedKey("different");
  expect(ui.detailTab()).toBe("activity");
  rail.querySelector<HTMLButtonElement>('[aria-label="Local providers"]')!.click();
  expect(ui.page()).toBe("providers");
  setExtensionsPaused(true);
  expect(rail.querySelector('[aria-label="Local providers"]')).toBeNull();
  expect(ui.page()).toBe("sessions");
  expect(tab.entry(row).show).toBe(false);
  expect(requests()).toEqual([{ op: "groups", provider }]);
});

it("pins form commands to their view and fetches fresh data only after success", async () => {
  ipc.invoke.mockResolvedValueOnce({ token, view }).mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token, view: { ...view, title: "Updated", revision: 2 } });
  const host = mount(ProviderPage);
  await settle();
  const input = host.querySelector("input")!;
  input.value = "Paris";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  button("Go").click();
  expect(button("More").disabled).toBe(true);
  await settle();
  expect(host.querySelector("h3")?.textContent).toBe("Updated");
  expect(requests()).toEqual([
    { op: "view", ...page }, { op: "command", ...page, token, id: "find", value: "Paris" }, { op: "view", ...page },
  ]);
});

it("rejects late reads and stale commands after switching sessions or providers", async () => {
  const [selected, select] = createSignal(row);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  let release!: (v: unknown) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(resolve => { release = resolve; }))
    .mockResolvedValue({ token, view });
  const host = mount(ProviderTab);
  select({ ...row, runId: "replacement" });
  await settle();
  release({ token, view: { ...view, title: "Outdated" } });
  await settle();
  expect(host.querySelector("h3")?.textContent).toBe("Weather");
  const stale = button("More");
  button(second).click();
  document.body.append(stale);
  stale.click();
  await settle();
  const [first, next] = requests();
  expect(first.selection).toMatch(/^[a-f0-9]{32}$/);
  expect(next.selection).not.toBe(first.selection);
  expect(requests()).toEqual([
    { op: "view", provider, surface: "tab", selection: first.selection },
    { op: "view", provider, surface: "tab", selection: next.selection },
    { op: "view", provider: second, surface: "tab", selection: next.selection },
  ]);
  expect(JSON.stringify(requests())).not.toContain("private");
  select({ ...row, state: "archived" });
  expect(host.querySelector("h3")).toBeNull();
});

it.each(["stale", "refused"])("requires an explicit refresh after %s", async status => {
  ipc.invoke.mockResolvedValueOnce({ token, view }).mockResolvedValueOnce({ status }).mockResolvedValue({ token, view });
  const host = mount(ProviderPage);
  await settle();
  button("More").click();
  await settle();
  expect(host.querySelector("[role=alert]")).toBeTruthy();
  expect(button("More").disabled).toBe(true);
  expect(requests()).toHaveLength(2);
  button("Refresh").click();
  await settle();
  expect(button("More").disabled).toBe(false);
  expect(requests()[2]).toEqual({ op: "view", ...page });
});

it("reconciles an uncertain command across remounts without retrying, even on refresh", async () => {
  const viewRead = { op: "view", ...page };
  const check = { op: "outcome", ...page, token };
  ipc.invoke.mockResolvedValueOnce({ token, view }).mockRejectedValueOnce(new Error("/private/path"))
    .mockResolvedValueOnce({ token: "c".repeat(32), view }).mockResolvedValueOnce({ status: "unknown" })
    .mockResolvedValueOnce({ token: "d".repeat(32), view }).mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token: "e".repeat(32), view });
  mount(ProviderPage);
  await settle();
  button("More").click();
  await settle();
  expect(document.body.textContent).not.toContain("/private/path");
  cleanup.pop()!();
  mount(ProviderPage);
  await settle();
  button("Check outcome").click();
  await settle();
  button("Refresh").click();
  await settle();
  expect(button("More").disabled).toBe(true);
  button("Check outcome").click();
  await settle();
  expect(button("More").disabled).toBe(false);
  expect(requests()).toEqual([viewRead, { op: "command", ...page, token, id: "more" }, viewRead, check, viewRead, check, viewRead]);
});

it("preserves the original tab pin but never the old view or input while a result is pending", async () => {
  const [selected, select] = createSignal(row);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  let finish!: (v: unknown) => void;
  ipc.invoke.mockResolvedValueOnce({ token, view })
    .mockReturnValueOnce(new Promise(resolve => { finish = resolve; }))
    .mockResolvedValueOnce({ status: "applied", unexpected: true })
    .mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token: "c".repeat(32), view: { ...view, title: "Current" } });
  const host = mount(ProviderTab);
  await settle();
  const field = host.querySelector("input")!;
  field.value = "Madrid";
  field.dispatchEvent(new Event("input", { bubbles: true }));
  button("Go").click();
  select({ ...row, runId: "replacement" });
  expect(host.querySelector("article")).toBeNull();
  finish({ status: "unknown" });
  await settle();
  button("Check outcome").click();
  await settle();
  expect(host.querySelector("article")).toBeNull();
  button("Check outcome").click();
  await settle();
  const [first, command, check, again, refreshed] = requests();
  expect(command).toEqual({ ...first, op: "command", token, id: "find", value: "Madrid" });
  expect(check).toEqual({ ...first, op: "outcome", token });
  expect(again).toEqual(check);
  expect(refreshed.selection).not.toBe(first.selection);
  expect(host.querySelector("h3")?.textContent).toBe("Current");
  expect(host.querySelector("input")?.value).toBe("");
});

it("recovers a prior tab command from a fresh page read and checks its original pin without replay", async () => {
  const unresolved = { surface: "tab", selection: "5".repeat(32), token: "6".repeat(32) };
  ipc.invoke.mockResolvedValueOnce({ token, view, unresolved })
    .mockResolvedValueOnce({ token: "7".repeat(32), view })
    .mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token: "8".repeat(32), view });
  const host = mount(ProviderPage);
  await settle();
  expect(host.querySelector("[role=alert]")?.textContent).toContain("unknown");
  expect(button("More").disabled).toBe(true);
  button("Refresh").click();
  await settle();
  expect(button("Go").disabled).toBe(true);
  expect(host.querySelector("input")?.disabled).toBe(true);
  button("Check outcome").click();
  await settle();
  expect(button("More").disabled).toBe(false);
  const read = { op: "view", ...page };
  expect(requests()).toEqual([read, read, { op: "outcome", provider, ...unresolved }, read]);
});

it("does not restore an older unresolved pin over a newer command", async () => {
  let release!: (v: unknown) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(resolve => { release = resolve; }))
    .mockResolvedValueOnce({ token, view })
    .mockResolvedValueOnce({ status: "unknown" })
    .mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValue({ token: "3".repeat(32), view });
  mount(ProviderPage);
  mount(ProviderPage);
  await settle();
  button("More").click();
  await settle();
  release({ token, view, unresolved: { surface: "page", selection: null, token: "2".repeat(32) } });
  await settle();
  button("Check outcome").click();
  await settle();
  expect(requests().filter(req => req.op === "outcome")).toEqual([{ op: "outcome", ...page, token }]);
  expect(requests().filter(req => req.op === "command")).toHaveLength(1);
});

it("rejects malformed or provider-supplied recovery bindings before rendering actions", async () => {
  const pin = { surface: "page", selection: null, token };
  const host = mount(ProviderPage);
  await settle();
  for (const unresolved of [null, { ...pin, token: "bad" }, { ...pin, surface: "tab" },
    { ...pin, selection: token }, { ...pin, provider: second }, { ...pin, surface: "other" }]) {
    ipc.invoke.mockResolvedValueOnce({ token, view, unresolved });
    button("Refresh").click();
    await settle();
    expect(host.querySelector("article")).toBeNull();
    expect(button("Check outcome")).toBeUndefined();
  }
});

it("drops malformed native responses before rendering anything actionable", async () => {
  ipc.invoke.mockResolvedValueOnce({ token: "not-a-token", view }).mockResolvedValueOnce({ token, view: { ...view, href: "" } });
  const host = mount(ProviderPage);
  await settle();
  expect(host.querySelector("article")).toBeNull();
  button("Refresh").click();
  await settle();
  expect(host.querySelector("article")).toBeNull();
  expect(host.textContent).toContain("Could not load");
});

it("opens the matched provider, respects manual switches and removes attribution on pause", async () => {
  const { sessionMembership } = await import("./sessionGroups");
  const { openSessionGroup } = await import("../ui/sessions/SessionList");
  const machine = crypto.randomUUID();
  const actual = { ...row, launchId: crypto.randomUUID(), runId: crypto.randomUUID(), conversationId: crypto.randomUUID() };
  const entry = { machine, launch: actual.launchId, run: actual.runId, conversation: actual.conversationId,
    primary: false, label: "Probe" };
  const group = { id: "main", label: "<i>West</i>", members: [entry] };
  vi.spyOn(ui, "selected").mockReturnValue(actual);
  ipc.invoke.mockResolvedValueOnce({ generation: crypto.randomUUID(), groups: [] })
    .mockResolvedValueOnce({ generation: crypto.randomUUID(), groups: [group] })
    .mockResolvedValue({ token, view });
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  await settle();
  const read = () => sessionMembership(() => [actual], () => machine);
  const display = read().get(actual.key)!;
  const host = document.body.appendChild(document.createElement("div"));
  cleanup.push(render(() => display.strip!(() => openSessionGroup(actual.key, display)), host));
  const strip = host.querySelector("button")!;
  expect(strip.textContent).toContain(group.label);
  expect(strip.querySelector("i")).toBeNull();
  strip.click();
  expect(ui.selectedKey()).toBe(actual.key);
  expect(ui.detailTab()).toBe("providers");
  mount(ProviderTab);
  await settle();
  expect(button(second).getAttribute("aria-pressed")).toBe("true");
  expect(requests()).toEqual([{ op: "groups", provider }, { op: "groups", provider: second },
    { op: "view", provider: second, surface: "tab", selection: expect.stringMatching(/^[a-f0-9]{32}$/) }]);
  button(provider).click();
  await settle();
  expect(button(provider).getAttribute("aria-pressed")).toBe("true");
  strip.click();
  await settle();
  expect(button(second).getAttribute("aria-pressed")).toBe("true");
  setExtensionsPaused(true);
  expect(read().size).toBe(0);
  ui.setSelectedKey("another");
  strip.click();
  expect(ui.selectedKey()).toBe("another");
  expect(JSON.stringify(requests())).not.toContain(actual.launchId);
});
