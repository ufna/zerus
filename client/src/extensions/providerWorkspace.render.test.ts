// @vitest-environment happy-dom
import { createComponent, createRoot, createSignal, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import * as bridge from "../bridge";
import * as ui from "../store/ui";
import * as visibility from "../store/visibility";
import { Rail } from "../ui/components/Rail";
import { ProviderPage, ProviderTab } from "../ui/providers/ProviderScreen";
import type { Session } from "../ui/sessions/types";
import { setExtensionsPaused } from "./diagnostics";
import { providerRegistry } from "./localProviders";
import { localProviders, providerNames, providerWorkspace } from "./providerWorkspace";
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
  ipc.invoke.mockResolvedValueOnce({ providers: [provider, second] })
    .mockResolvedValueOnce({ available: false, reason: "operator", providers: [] });
  discover()();
  discover()();
  await vi.waitFor(() => expect(localProviders()).toEqual([provider, second]));
  expect(requests()).toEqual([{ op: "list" }]);
  expect(ipc.invoke.mock.calls.filter(([name]) => name === "local_provider")).toEqual([
    ["local_provider", { request: { op: "list" } }],
  ]);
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
  vi.useRealTimers();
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

it("keeps an external operator's selection separate from installed tools with the same ID", async () => {
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  const item = { id: provider, name: "Forecast", digest: "a".repeat(64), generation: "5".repeat(32), enabled: true };
  const operator = { available: false, reason: "operator" };
  ipc.invoke.mockResolvedValueOnce({ ...operator, providers: [item] }).mockResolvedValueOnce({ ...operator, providers: [] });
  const snapshot = await providerRegistry.refresh();
  await providerRegistry.add();
  await providerRegistry.change("remove", snapshot!.providers[0]);
  expect(ipc.invoke.mock.calls).toEqual([
    ["local_provider", { request: { op: "list" } }],
    ["local_provider", { request: { op: "remove", id: item.id, generation: item.generation } }],
  ]);
  expect(localProviders()).toEqual([provider, second]);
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

it.each(["5".repeat(32), "member." + "7".repeat(32)])("recovers a prior tab command for %s on its original pin without replay", async selection => {
  const unresolved = { surface: "tab", selection, token: selection.startsWith("member.") ? "a".repeat(32) : "6".repeat(32) };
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
    { ...pin, selection: token }, { ...pin, provider: second }, { ...pin, surface: "other" },
    { ...pin, selection: "member." + token }, { ...pin, surface: "tab", selection: "member." + token + "0" },
    { ...pin, surface: "tab", selection: "member." + token.toUpperCase() }]) {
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

it("groups notices even before a session starts and only navigates on Open", async () => {
  const firstText = "<b>Inspect this update</b>";
  ipc.invoke.mockResolvedValueOnce({ generation: crypto.randomUUID(), groups: [], notices: [firstText] })
    .mockResolvedValueOnce({ generation: crypto.randomUUID(), groups: [], notices: ["One", "Two"] })
    .mockResolvedValue({ token, view });
  cleanup.push(createRoot(stop => { providerWorkspace.mount(); return stop; }));
  await settle();
  const host = mount(ProviderPage);
  await settle();
  const summary = host.querySelector("details.provider-bulletin") as HTMLDetailsElement;
  expect(summary.open).toBe(false);
  expect(summary.querySelector("summary strong")?.textContent).toBe("3");
  expect(summary.querySelector("li")?.textContent).toBe(firstText);
  expect(summary.querySelector("li b")).toBeNull();
  summary.open = true;
  expect([...summary.querySelectorAll("section header strong")].map(x => x.textContent))
    .toEqual([provider, second]);
  summary.querySelectorAll("button")[1].click();
  await settle();
  expect(summary.open).toBe(false);
  expect(document.activeElement).toBe(button(second));
  expect(button(second).getAttribute("aria-pressed")).toBe("true");
  expect(requests()).toEqual([{ op: "groups", provider }, { op: "groups", provider: second },
    { op: "view", ...page }, { op: "view", ...page, provider: second }]);
  vi.spyOn(ui, "selected").mockReturnValue(row);
  expect(mount(ProviderTab).querySelector(".provider-bulletin")).toBeNull();
  setExtensionsPaused(true);
  expect(host.querySelector(".provider-bulletin")).toBeNull();
});

it("opens the matched provider, respects manual switches and removes attribution on pause", async () => {
  const { trackSessionMembership } = await import("./sessionGroups");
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
  const read = createRoot(stop => { cleanup.push(stop); return trackSessionMembership(() => [actual], () => machine); });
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

async function memberTab() {
  const { trackSessionMembership } = await import("./sessionGroups");
  const { openSessionGroup } = await import("../ui/sessions/SessionList");
  vi.useFakeTimers();
  const machine = crypto.randomUUID();
  const actual = { ...row, launchId: crypto.randomUUID(), runId: crypto.randomUUID(), conversationId: crypto.randomUUID() };
  const member = { machine, launch: actual.launchId, run: actual.runId, conversation: actual.conversationId,
    primary: true, label: "Owner", selection: "member." + "a".repeat(32) };
  const report = { generation: crypto.randomUUID(), groups: [{ id: "batch", label: "Survey", members: [member] }] };
  const [rows, replace] = createSignal([actual]);
  const [selected, select] = createSignal<Session>(actual);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  const readView = vi.fn().mockResolvedValue({ token, view });
  ipc.invoke.mockImplementation((name, { request }) => {
    if (name !== "provider_views") return;
    if (request.op === "groups") return request.provider === second ? report : { status: "unsupported" };
    if (request.op === "view") return readView();
    return { status: request.op === "command" ? "unknown" : "applied" };
  });
  const memberships = createRoot(stop => {
    cleanup.push(stop);
    providerWorkspace.mount();
    return trackSessionMembership(rows, () => machine);
  });
  await settle();
  const membership = () => memberships().get(actual.key)!;
  const open = () => openSessionGroup(actual.key, membership());
  open();
  const host = mount(ProviderTab);
  await settle();
  const memberView = { op: "view", provider: second, surface: "tab", selection: member.selection };
  const reads = () => requests().filter(request => request.op !== "groups");
  expect(reads()).toEqual([memberView]);
  return { member, memberView, actual, report, host, replace, select, readView, reads, membership, open };
}

it("ignores click and keyboard activation of a retired strip whose card now points at another member selection", async () => {
  const { member, reads, membership, open } = await memberTab();
  const card = document.body.appendChild(document.createElement("div"));
  const dispose = render(() => membership().strip!(open), card);
  const retired = card.querySelector("button")!;
  member.selection = "member." + "c".repeat(32);
  await vi.advanceTimersByTimeAsync(10_000);
  dispose();
  expect(reads()[1].selection).toMatch(/^[a-f0-9]{32}$/);
  card.append(retired);
  retired.click();
  for (const key of ["Enter", " "]) retired.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  expect(reads()).toHaveLength(2);
  retired.remove();
  cleanup.push(render(() => membership().strip!(open), card));
  card.querySelector("button")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(reads()[2].selection).toBe(member.selection);
});

it("defers the anonymous fallback until visible and requires fresh activation of a withdrawn member", async () => {
  const [hidden, hide] = createSignal(false);
  vi.spyOn(visibility, "pageHidden").mockImplementation(hidden);
  const { memberView, host, reads, open } = await memberTab();
  const previous = button("More");
  hide(true);
  expect(host.querySelector("article")).toBeNull();
  document.body.append(previous);
  previous.click();
  await vi.advanceTimersByTimeAsync(20_000);
  expect(reads()).toEqual([memberView]);
  hide(false);
  await settle();
  expect(reads()).toEqual([memberView, { ...memberView, selection: expect.stringMatching(/^[0-9a-f]{32}$/) }]);
  open();
  expect(reads()[2]).toEqual(memberView);
});

it("keeps typed input over a benign projection refresh and checks the original member after a conflict", async () => {
  const { member, memberView, actual, host, replace, reads, open } = await memberTab();
  const input = host.querySelector("input")!;
  input.value = "Madrid";
  input.dispatchEvent(new Event("input", { bubbles: true }));
  member.label = "Reviewer";
  await vi.advanceTimersByTimeAsync(10_000);
  button(second).click();
  expect(host.querySelector("input")).toBe(input);
  expect(input.value).toBe("Madrid");
  button("Go").click();
  await settle();
  expect(reads()).toEqual([memberView, { ...memberView, op: "command", token, id: "find", value: "Madrid" }]);
  replace([actual, { ...actual, key: "ambiguous" }]);
  await settle();
  const fallback = reads()[2];
  expect(fallback).toEqual({ ...memberView, selection: expect.stringMatching(/^[0-9a-f]{32}$/) });
  expect(host.querySelector("input")?.value).toBe("");
  expect(button("More").disabled).toBe(true);
  button("Check outcome").click();
  await settle();
  expect(reads().slice(3)).toEqual([{ ...memberView, op: "outcome", token }, fallback]);
  replace([actual]);
  expect(reads()).toHaveLength(5);
  open();
  await settle();
  expect(reads()[5]).toEqual(memberView);
  expect(JSON.stringify(reads())).not.toContain(actual.launchId);
});

it("discards old member controls and late reads on refresh, provider changes and generation loss", async () => {
  const { memberView, actual, report, host, select, readView, reads, open } = await memberTab();
  const stale = button("More");
  button("Refresh").click();
  await settle();
  document.body.append(stale);
  stale.click();
  stale.remove();
  expect(reads()).toEqual([memberView, memberView]);
  const switched = button("More");
  button(provider).click();
  await settle();
  document.body.append(switched);
  switched.click();
  switched.remove();
  expect(reads()[2]).toEqual({ ...memberView, provider, selection: expect.stringMatching(/^[0-9a-f]{32}$/) });
  button(second).click();
  await settle();
  expect(reads()[3]).toEqual({ ...memberView, selection: reads()[2].selection });
  let release!: (v: unknown) => void;
  readView.mockReturnValueOnce(new Promise(resolve => { release = resolve; }));
  open();
  expect(reads()[4]).toEqual(memberView);
  report.generation = crypto.randomUUID();
  await vi.advanceTimersByTimeAsync(10_000);
  expect(reads()[5]).toEqual(reads()[3]);
  release({ token, view: { ...view, title: "Outdated" } });
  await settle();
  expect(host.querySelector("h3")?.textContent).toBe("Weather");
  open();
  await settle();
  expect(reads()[6]).toEqual(memberView);
  const previous = button("More");
  select({ ...actual, key: "other", computer: "another" });
  await settle();
  document.body.append(previous);
  previous.click();
  expect(reads()[7].selection).toMatch(/^[a-f0-9]{32}$/);
  select(actual);
  await settle();
  expect(reads()[8]).toEqual({ ...memberView, provider, selection: expect.stringMatching(/^[a-f0-9]{32}$/) });
  expect(reads().some(r => r.op === "command")).toBe(false);
});
