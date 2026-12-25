// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { ViewMemory } from "../view-memory";
import * as accounts from "../../store/accounts";
import * as overview from "../../store/overview";
import * as packages from "../../extensions/packages";
import { readLayout } from "../../extensions/overviewLayout";
import * as dashboard from "../../store/dashboard";
import { NOW, machineMeta, projected, rowOut, usageOf } from "../../store/testing";
import { applyBatch } from "../../store/catalog";
import { restoreSettings, setSetting } from "../../store/settings";
import { emptyAccounts, emptyBatch, type Account, type ProjectedWindow, type ViewRow } from "../../types";
import { resumeIndex, type FeedPosition } from "./overview-return";
import { OverviewScreen } from "./Overview";

vi.mock("../../store/latest", async (original) => ({
  ...await original<object>(), useNow: () => () => 1_793_000_000,
}));
let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.(); dispose = undefined; document.body.replaceChildren(); vi.restoreAllMocks();
  applyBatch({ ...emptyBatch(), replaces: [{ computer: "", rows: [] }] }); restoreSettings();
});

describe("Overview Main only catalog parents", () => {
  const machine = "11111111-1111-4111-8111-111111111111";
  const parentId = "00000000-0000-4000-8000-000000000001";

  it.each([
    ["idle", { status: "ready", phase: "idle" }, false],
    ["usage-limited", { status: "error", phase: "error", summary: "Weekly usage limit reached", needs_attention: false }, false],
    ["archived", { status: "archived", state: "archived", archive_id: "synthetic-archive" }, true],
    ["missing", undefined, true],
  ] as const)("filters a child with a %s parent, and leaves With sub-sessions unchanged", async (_, parent, shown) => {
    await setSetting("client/overviewSubSessions", false, { persist: false });
    const child = rowOut("", 2, { title: "Synthetic child", status: "working", parent: {
      machine, session_id: parentId, conversation_id: "parent-conversation", run_id: "parent-run", name: "claude/sample-project/t1", state: "live",
    } });
    const rows = parent ? [rowOut("", 1, { session_id: parentId, needs_attention: false, ...parent } as Partial<ViewRow>), child] : [child];
    applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }],
      machines: [{ computer: "", machine: machineMeta("workstation", {}, { machine_id: machine }) }],
      replaces: [{ computer: "", rows }] });
    vi.spyOn(accounts, "accountsPage").mockReturnValue(emptyAccounts());
    const host = document.createElement("div"); document.body.append(host);
    dispose = render(() => createComponent(OverviewScreen, {}), host);
    expect(host.querySelectorAll(".ov-cell")).toHaveLength(shown ? 1 : 0);
    expect(host.querySelector(".ov-cell")?.textContent ?? "").not.toContain("Weekly usage limit reached");
    const toggle = [...host.querySelectorAll("button")].find((b) => b.textContent?.startsWith("With sub-sessions"))!;
    toggle.click();
    await Promise.resolve();
    expect(toggle.getAttribute("aria-pressed")).toBe("true");
    expect(host.querySelectorAll(".ov-cell")).toHaveLength(1);
    expect(host.querySelector(".ov-cell")?.textContent).toContain("Synthetic child");
  });
});

function show(windows: ProjectedWindow[]) {
  const account: Account = { key: "fixture", label: "Work", provider: "claude", installed: true, machines: [], members: [],
    usage: usageOf({ windows }), permission: { source: "Default" }, identity_lines: [], identity_note: null };
  vi.spyOn(accounts, "accountsPage").mockReturnValue({ ...emptyAccounts(), snapshot: true, overview: [account] });
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(OverviewScreen, {}), host);
  return host.querySelector(".ov-acard")?.textContent;
}

it("omits retired Antigravity account cards", () => {
  const account: Account = { key: "agy", label: "Google Antigravity", provider: "agy", installed: true, machines: [], members: [],
    usage: usageOf({ provider: "agy" }), permission: { source: "" }, identity_lines: [], identity_note: null };
  vi.spyOn(accounts, "accountsPage").mockReturnValue({ ...emptyAccounts(), snapshot: true, accounts: [account], overview: [account] });
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(OverviewScreen, {}), host);
  expect(host.querySelector(".ov-acard")).toBeNull();
  expect(host.textContent).not.toContain("Google Antigravity");
});

describe("dashboard account reset countdowns", () => {
  it.each([0, 34, 100])("shows the reset time at %s percent used", (used) => {
    expect(show([projected({ used, resets_at: NOW + 7200 })])).toContain(`5h ${used}% (2h 0m)`);
  });

  it("shows each displayed limit's own reset and does not invent an unknown reset", () => {
    const text = show([projected({ used: 34, resets_at: NOW + 7200 }), projected({ id: "week", minutes: 10080, used: 12, resets_at: null })]);
    expect(text).toContain("5h 34% (2h 0m)");
    expect(text).toContain("7d 12% (reset unknown)");
  });

  it("asks for refreshed usage once a window expires", () => {
    const text = show([projected({ used: 34, resets_at: NOW - 60 })]);
    expect(text).toContain("5h refresh");
    expect(text).not.toContain("2h 0m");
  });
});

describe("dashboard DeepSeek API-key balance", () => {
  it("shows the Total as a symbol amount and names it in full on hover", () => {
    const usage = usageOf({ provider: "dsh", status: "configured", balances: [
      { kind: "Total", balance: "6.20", currency: "USD" }, { kind: "Topped up", balance: "6.20", currency: "USD" }, { kind: "Granted", balance: "0.00", currency: "USD" }] });
    const account: Account = { key: "dsh", label: "DeepSeek API", provider: "dsh", installed: true, machines: [], members: [],
      usage, permission: { source: "Default" }, identity_lines: [], identity_note: null };
    vi.spyOn(accounts, "accountsPage").mockReturnValue({ ...emptyAccounts(), snapshot: true, overview: [account] });
    const host = document.createElement("div"); document.body.append(host);
    dispose = render(() => createComponent(OverviewScreen, {}), host);
    const summary = host.querySelector(".ov-acard .um-summary");
    expect(summary?.querySelector("[aria-hidden='true']")?.textContent).toBe("$6.20");
    expect(summary?.getAttribute("title")).toBe("Balance: 6.20 USD\nTopped up: 6.20 USD\nGranted: 0.00 USD");
    expect(summary?.textContent).not.toContain("Total");
  });
});

function mount(rows: ReturnType<typeof rowOut>[], overview: Account[] = [], hosts = [""], memory = new Map<symbol, unknown>()) {
  const host = document.createElement("div");
  document.body.append(host);
  vi.spyOn(accounts, "accountsPage").mockReturnValue({ ...emptyAccounts(), snapshot: true, overview });
  applyBatch({ ...emptyBatch(), computers: hosts.map(computer => ({ computer, status: "live", attempt: 0 })),
    machines: hosts.map(computer => ({ computer, machine: machineMeta(computer || "workstation") })),
    replaces: hosts.map(computer => ({ computer, rows: rows.filter(s => s.computer === computer) })) });
  dispose = render(() => createComponent(ViewMemory.Provider, {
    value: memory, get children() { return createComponent(OverviewScreen, {}); },
  }), host);
  return host;
}

it("retains keyed buttons through progress and cross-group moves and animates the very first insertion", async () => {
  const host = mount([1, 2].map(n => rowOut("", n, { status: "working", title: "Work " + n })));
  const list = () => [...host.querySelectorAll<HTMLButtonElement>(".ov-live .ov-cell")];
  const [two, one] = list();
  const animate = vi.fn(() => ({ cancel: vi.fn() }));
  const previous = Object.getOwnPropertyDescriptor(Element.prototype, "animate");
  Object.defineProperty(Element.prototype, "animate", { configurable: true, value: animate });
  try {
    one.focus();
    applyBatch({ ...emptyBatch(), upserts: [rowOut("", 1, { status: "working", title: "Work 1", summary: "New progress", updated_at: NOW + 100 })] });
    await Promise.resolve();
    expect(list()[0]).toBe(two);
    expect(list()[1]).toBe(one);
    expect(one.textContent).toContain("New progress");
    expect(animate).not.toHaveBeenCalled();
    applyBatch({ ...emptyBatch(), upserts: [rowOut("", 3, { status: "working" })] });
    await Promise.resolve();
    expect(list()[1]).toBe(one);
    expect(animate).toHaveBeenCalled();
    applyBatch({ ...emptyBatch(), upserts: [rowOut("", 1, { status: "attention", phase: "approval", needs_attention: true, needs_action: true })] });
    await Promise.resolve();
    expect(list()[0]).toBe(one);
    expect(document.activeElement).toBe(one);
    expect(one.textContent).toContain("Approval");
  } finally {
    if (previous) Object.defineProperty(Element.prototype, "animate", previous);
    else Reflect.deleteProperty(Element.prototype, "animate");
  }
});

it("keeps a machine card in place across stale readings, recovery and a dashboard refresh", () => {
  const refresh = vi.spyOn(dashboard, "refreshDashboard").mockResolvedValue();
  const host = mount([]);
  const card = host.querySelector<HTMLButtonElement>(".ov-mcard")!;
  const sample = (age: number) => applyBatch({ ...emptyBatch(), machines: [{
    computer: "", machine: machineMeta("workstation", { dashboard_interval_ms: 2000, sampled_at: NOW - age }),
  }] });
  const meter = card.querySelector<HTMLElement>(".ov-metric")!;
  expect(meter.title).toMatch(/Last sample .*\d\d:\d\d:\d\d/);
  sample(12);
  expect(card.querySelector(".ov-late")?.textContent).toBe("Stale");
  expect(meter.dataset.level).toBe("unknown");
  const button = host.querySelector<HTMLButtonElement>('.ov-top [aria-label="Refresh dashboard"]')!;
  expect(button.textContent?.trim()).toBe("");
  expect(button.querySelector("svg")).not.toBeNull();
  expect(button.dataset.tip).toContain("Refresh machines, sessions and account limits");
  button.click();
  expect(refresh).toHaveBeenCalledOnce();
  sample(0);
  expect(host.querySelector(".ov-mcard")).toBe(card);
  expect(card.querySelector(".ov-late")).toBeNull();
  expect(meter.dataset.level).toBe("normal");
});

it("shows new percentages synchronously and keeps the same bar for the CSS transition", () => {
  const host = mount([]);
  const metric = host.querySelector(".ov-metric")!;
  const bar = metric.querySelector<HTMLElement>(".ov-track i")!;
  expect(metric.querySelector("b")?.textContent).toBe("12%");
  applyBatch({ ...emptyBatch(), machines: [{ computer: "", machine: machineMeta("workstation", { cpu_percent: 91 }) }] });
  expect(metric.querySelector("b")?.textContent).toBe("91%");
  expect(metric.querySelector(".ov-track i")).toBe(bar);
  expect(bar.style.transform).toBe("scaleX(0.91)");
  applyBatch({ ...emptyBatch(), machines: [{ computer: "", machine: machineMeta("workstation", { cpu_percent: null }) }] });
  expect(metric.querySelector("b")?.textContent).toBe("—");
  expect(metric.querySelector(".ov-track")).toBeNull();
});

it("bounds all three previews and pages through machines without moving the session list", () => {
  const rows = Array.from({ length: 500 }, (_, i) => rowOut("", i, i < 10
    ? { status: "attention", phase: "input", needs_attention: true, needs_action: true }
    : { status: i < 100 ? "scheduled" : "working" }));
  const host = mount(rows, [], ["", "alpha", "beta", "gamma", "delta", "omega"]);
  expect(host.querySelectorAll(".ov-live .ov-cell")).toHaveLength(4 + 6 + 3);
  const first = host.querySelector(".ov-cell");
  expect(host.querySelectorAll(".ov-mcard")).toHaveLength(3);
  host.querySelector<HTMLButtonElement>('.ov-top [aria-label="Next"]')!.click();
  expect(host.querySelectorAll(".ov-mcard")).toHaveLength(3);
  expect(host.querySelector(".ov-mgrid")?.textContent).toContain("omega");
  expect(host.querySelector(".ov-cell")).toBe(first);
  host.querySelector<HTMLButtonElement>('.ov-top [aria-expanded]')!.click();
  expect(host.querySelector(".ov-top [aria-expanded]")?.getAttribute("aria-expanded")).toBe("false");
});

it("resizes both preview pages around the previous first card without loading the feeds again", async () => {
  const feed = vi.spyOn(dashboard, "useDashboardFeed");
  const load = vi.spyOn(accounts, "loadAccounts");
  const rows: Account[] = Array.from({ length: 28 }, (_, i) => ({
    key: "account-" + i, label: "Work " + i, provider: "codex", installed: true, machines: [], members: [],
    permission: { source: "" }, identity_lines: [], identity_note: null, usage: usageOf({}),
  }));
  const memory = new Map<symbol, unknown>();
  const hosts = ["", "alpha", "beta", "delta", "gamma", "omega"];
  let host = mount([], rows, hosts, memory);
  const click = (selector: string) => host.querySelector<HTMLButtonElement>(selector)!.click();
  const machines = () => [...host.querySelectorAll(".ov-mcard .mbadge")].map(el => el.textContent);
  const limits = () => [...host.querySelectorAll<HTMLElement>(".ov-preview .ov-acard")].map(el => el.dataset.key);
  const machineSize = (n: number) => setSetting("client/extensionMachineCards", n, { persist: false });
  const previewSize = (n: number) => setSetting("client/extensionLimitPreview", n, { persist: false });
  const machineList = machines();
  const accountList = limits();
  click('.ov-top [aria-label="Next"]');
  click('.ov-pages [aria-label="Next"]');
  machineList.push(...machines());
  accountList.push(...limits());
  await machineSize(2);
  await previewSize(8);
  expect(machines()).toEqual(machineList.slice(2, 4));
  expect(limits()).toEqual(accountList.slice(8, 16));
  expect(host.querySelector(".ov-mgrid")?.getAttribute("data-count")).toBe("2");
  await machineSize(1);
  await previewSize(4);
  expect(machines()).toEqual(machineList.slice(2, 3));
  expect(limits()).toEqual(accountList.slice(8, 12));
  click('.ov-limits .ov-heading .su-link');
  expect(host.querySelectorAll(".ov-directory .ov-acard")).toHaveLength(24);
  expect(feed).toHaveBeenCalledOnce();
  expect(accounts.accountsPage).toHaveBeenCalledOnce();
  expect(load).not.toHaveBeenCalled();

  dispose!();
  host.remove();
  await machineSize(2);
  await previewSize(8);
  host = mount([], rows.slice(1), hosts.filter(name => name !== "alpha"), memory);
  expect(machines()).toContain(machineList[2]);
  expect(limits()).toContain(accountList[8]);
  await machineSize(0);
  await previewSize(6);
  expect(machines()).toHaveLength(3);
  expect(limits()).toHaveLength(12);
});

it("distinguishes accounts with the same name by their leading agent mark in both lists and details", () => {
  const host = mount([], ["codex", "dsh"].map(provider => ({
    key: provider, label: "Work", provider, installed: true, machines: [], members: [],
    permission: { source: "" }, identity_lines: [], identity_note: null, usage: usageOf({ provider }),
  })));
  const check = (scope: string) => {
    for (const [key, name] of [["codex", "Codex"], ["dsh", "DeepSeek"]]) {
      const identity = host.querySelector(`${scope} [data-key="${key}"] .ov-identity`)!;
      expect(identity.firstElementChild?.matches(`.agent-tile[title="${name}"]`)).toBe(true);
      expect(identity.querySelector(".sr-only")?.textContent).toBe(name);
      expect(identity.querySelector("b")?.textContent).toBe("Work");
    }
  };
  check(".ov-preview");
  host.querySelector<HTMLButtonElement>(".ov-limits .ov-heading .su-link")!.click();
  check(".ov-directory");
  host.querySelector<HTMLButtonElement>(".ov-filters .tu-accounts")!.click();
  expect([...host.querySelectorAll(".ov-picker .agent-tile")].map(tile => tile.getAttribute("title"))).toEqual(["Codex", "DeepSeek"]);
  host.querySelector<HTMLButtonElement>(".ov-picker .primary")!.click();
  host.querySelector<HTMLButtonElement>('.ov-directory [data-key="dsh"]')!.click();
  expect(host.querySelector(".dlg-head .agent-tile")?.getAttribute("title")).toBe("DeepSeek");
});

it("shares sorting across both limit views and resets the page on an order change", () => {
  const overview: Account[] = Array.from({ length: 24 }, (_, i) => ({
    key: "account-" + i, label: "Work " + i, provider: "codex", installed: true, machines: [], members: [],
    permission: { source: "" }, identity_lines: [], identity_note: null,
    usage: usageOf({ windows: [projected({ used: i === 17 ? 100 : 10, resets_at: null })] }),
  }));
  const host = mount([], overview);
  const labels = () => [...host.querySelectorAll(".ov-preview .ov-acard b")].map(b => b.textContent);
  const first = labels();
  expect(first).toHaveLength(12);
  expect(first[0]).toBe("Work 17");
  host.querySelector<HTMLButtonElement>('.ov-pages [aria-label="Next"]')!.click();
  expect(new Set(first.concat(labels())).size).toBe(24);
  host.querySelector<HTMLButtonElement>(".ov-preview .ov-sort button:nth-child(2)")!.click();
  expect(labels()[0]).toBe("Work 0");
  host.querySelector<HTMLButtonElement>(".ov-heading .tu-coverage")!.click();
  expect(host.querySelectorAll(".ov-directory .ov-acard")).toHaveLength(1);
  expect(host.querySelector(".ov-directory .ov-acard b")?.textContent).toBe("Work 17");
  expect(host.querySelector(".ov-directory .ov-sort [aria-pressed=true]")?.textContent).toContain("Name");
});

it("remembers machine visibility and the page containing the first account in a sorted view", () => {
  const memory = new Map<symbol, unknown>();
  const rows: Account[] = Array.from({ length: 28 }, (_, i) => ({
    key: "account-" + i, label: "Work " + i, provider: "codex", installed: true, machines: [], members: [],
    permission: { source: "" }, identity_lines: [], identity_note: null, usage: usageOf({}),
  }));
  let host = mount([], rows, [""], memory);
  const click = (selector: string) => host.querySelector<HTMLButtonElement>(selector)!.click();
  click(".ov-top [aria-expanded]");
  click(".ov-preview .ov-sort button:nth-child(2)");
  click('.ov-pages [aria-label="Next"]');
  const first = host.querySelector<HTMLElement>(".ov-acard")!.dataset.key;
  dispose!();
  host.remove();
  host = mount([], rows.slice(1), [""], memory);
  expect(host.querySelector(".ov-top [aria-expanded]")?.getAttribute("aria-expanded")).toBe("false");
  expect(host.querySelector(".ov-sort [aria-pressed=true]")?.textContent).toContain("Name");
  expect([...host.querySelectorAll<HTMLElement>(".ov-acard")].map(el => el.dataset.key)).toContain(first);
  click(".ov-preview .ov-sort button:nth-child(2)");
  expect(host.querySelector(".ov-pages button")?.hasAttribute("disabled")).toBe(true);
});

it("resumes a moved session by key, then its successor, then the nearest remaining row", () => {
  const cursor: FeedPosition = { group: 0, expanded: false, id: "a", next: "b", delta: 5, index: 24 };
  const lookup = (...keys: string[]) => resumeIndex(keys.map(key => ({ key })), cursor);
  expect(lookup("b", "c", "a")).toBe(2);
  expect(lookup("c", "b", "d")).toBe(1);
  expect(lookup("c")).toBe(0);
  expect(lookup()).toBe(-1);
});

it("mounts each optional block once and keeps the session list in place across changes", async () => {
  const feed = vi.spyOn(dashboard, "useDashboardFeed");
  const machines = (on: boolean) => setSetting("extensions/overview.machines", on, { persist: false });
  const limits = (on: boolean) => setSetting("extensions/overview.account-limits", on, { persist: false });
  await machines(false);
  await limits(false);
  const host = mount([rowOut("", 1, { status: "working", title: "Work" })]);
  const reads = vi.mocked(accounts.accountsPage);
  const session = host.querySelector<HTMLButtonElement>(".ov-live .ov-cell")!;
  expect(session).toBeTruthy();
  session.focus();
  expect(feed).not.toHaveBeenCalled();
  expect(reads).not.toHaveBeenCalled();
  expect(host.querySelector(".ov-mcard, .ov-machines, .ov-limits, .ov-shortcut")).toBeNull();

  await machines(true);
  expect(feed).toHaveBeenCalledOnce();
  const card = host.querySelector(".ov-mcard");
  expect(card).toBeTruthy();
  expect(reads).not.toHaveBeenCalled();
  await limits(true);
  expect(host.querySelector(".ov-limits")).toBeTruthy();
  expect(host.querySelector(".ov-shortcut")).toBeTruthy();
  expect(host.querySelector(".ov-mcard")).toBe(card);
  expect(feed).toHaveBeenCalledOnce();
  expect(reads).toHaveBeenCalledOnce();
  await machines(false);
  expect(host.querySelector(".ov-mcard, .ov-machines")).toBeNull();
  expect(host.querySelector(".ov-limits")).toBeTruthy();
  await limits(false);
  expect(host.querySelector(".ov-limits, .ov-shortcut")).toBeNull();
  expect(host.querySelector(".ov-live .ov-cell")).toBe(session);
  expect(document.activeElement).toBe(session);
});

it("reorders keyed blocks and restores geometry while leaving disabled extensions alone", async () => {
  const feed = vi.spyOn(dashboard, "useDashboardFeed");
  const use = vi.spyOn(packages, "usePackages");
  const rows = [rowOut("", 1, { status: "working", title: "Work" })];
  let host = mount(rows);
  const click = async (selector: string) => {
    host.querySelector<HTMLButtonElement>(selector)!.click();
    await Promise.resolve();
  };
  const cell = host.querySelector(".ov-cell");
  const machine = host.querySelector(".ov-mcard");
  const order = () => [...host.querySelectorAll(".ov-layout > :is(.ov-shelf, .ov-feed, .ov-limits)")].map(el => el.classList[0]);
  expect(order()).toEqual(["ov-shelf", "ov-feed", "ov-limits"]);
  await click(".ov-edit");
  await click('[data-part=sessions] .icon-btn');
  await click('[data-part=sessions] .ov-size');
  expect(order()).toEqual(["ov-feed", "ov-shelf", "ov-limits"]);
  expect(host.querySelector(".ov-layout.ov-arranged.ov-wide-sessions")).toBeTruthy();
  expect(host.querySelector(".ov-cell")).toBe(cell);
  expect(host.querySelector(".ov-mcard")).toBe(machine);
  expect(feed).toHaveBeenCalledOnce();
  expect(use).toHaveBeenCalledOnce();
  expect(accounts.accountsPage).toHaveBeenCalledOnce();

  for (const id of ["metrics", "machines", "sessions", "limits"]) await click('[data-part=' + id + '] [role=switch]');
  expect(order()).toEqual([]);
  dispose!();
  host.remove();
  vi.mocked(accounts.accountsPage).mockClear();
  host = mount(rows);
  expect(order()).toEqual([]);
  expect(host.querySelector(".ov-layout.ov-arranged.ov-wide-sessions")).toBeTruthy();
  expect(use).toHaveBeenCalledOnce();
  expect(feed).toHaveBeenCalledOnce();
  expect(accounts.accountsPage).not.toHaveBeenCalled();
  await click(".ov-edit");
  await click(".ov-editor footer button");
  expect(order()).toEqual(["ov-feed"]);
  expect(use).toHaveBeenCalledTimes(2);
  expect(host.querySelector(".ov-arranged")).toBeNull();
  expect(feed).toHaveBeenCalledOnce();
  expect(accounts.accountsPage).not.toHaveBeenCalled();
  await click("[data-part=machines] [role=switch]");
  await click("[data-part=limits] [role=switch]");
  expect(order()).toEqual(["ov-shelf", "ov-feed", "ov-limits"]);
});

it("does not construct session lanes or request optional stats when hidden", async () => {
  const original = overview.createOverview;
  const feeds = vi.fn();
  vi.spyOn(overview, "createOverview").mockImplementation((...args) => {
    const selectors = original(...args);
    return { ...selectors, createFeed: () => { feeds(); return selectors.createFeed(); } };
  });
  const use = vi.spyOn(packages, "usePackages");
  const layout = { version: 1, ...readLayout(""), hidden: { metrics: true, sessions: true } };
  await setSetting("client/overviewLayout", JSON.stringify(layout), { persist: false });
  const host = mount([rowOut("", 1, { status: "working", title: "Work" })]);
  applyBatch({ ...emptyBatch(), upserts: [rowOut("", 2, { status: "working", title: "More" })] });
  expect(host.querySelector(".ov-feed")).toBeNull();
  expect(feeds).not.toHaveBeenCalled();
  expect(use).not.toHaveBeenCalled();
  for (const broken of ["{", "x".repeat(513), JSON.stringify({ ...layout, version: 2 }),
    JSON.stringify({ ...layout, order: ["metrics", "machines", "machines", "unknown"] }),
    JSON.stringify({ ...layout, wide: { ...layout.wide, sessions: "false" } })]) {
    expect(readLayout(broken)).toEqual(readLayout(""));
  }
  await setSetting("client/overviewLayout", "{", { persist: false });
  expect(host.querySelectorAll(".ov-live .ov-cell")).toHaveLength(2);
  expect(feeds).toHaveBeenCalledOnce();
  expect(use).toHaveBeenCalledOnce();
});
