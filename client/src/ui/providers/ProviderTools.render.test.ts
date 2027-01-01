// @vitest-environment happy-dom
import { createComponent, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { setExtensionsPaused } from "../../extensions/diagnostics";
import type { InstalledProvider } from "../../extensions/localProviders";
import { attachConsole, disconnectConsole } from "../../extensions/providerConsole";
import { validTool, type ToolAction } from "../../extensions/providerTools";
import { publishInstalledProviders } from "../../extensions/providerWorkspace";
import * as ui from "../../store/ui";
import type { Session } from "../sessions/types";
import { ProviderPage, ProviderTab } from "./ProviderScreen";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), tools: vi.fn(), receipts: vi.fn(), views: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
const provider: InstalledProvider = {
  id: "cedar.weather", name: "Weather", enabled: true, generation: "a".repeat(32), digest: "b".repeat(64),
  session: { targets: 1, phase: "active", expires: Math.floor(Date.now() / 1000) + 3600 },
};
const { id, digest, generation } = provider;
const info = { op: "tool", id, digest, generation, action: "info" };
const receipt = { ...info, action: "receipt" };
const kit = "c".repeat(64);
const simple: ToolAction = { id: "report", label: "Report", description: "Read a report.", fields: [] };
const detailed: ToolAction = {
  id: "export_data", label: "Export", description: "Save a local report.", fields: [
    { id: "city", label: "City", kind: "text", optional: false },
    { id: "notes", label: "Notes", kind: "text", optional: true },
    { id: "range", label: "Range", kind: "choice", choices: ["Day", "Week"], optional: false },
    { id: "daily", label: "Daily totals", kind: "toggle", optional: false },
    { id: "destination", label: "Destination", kind: "folder", optional: false },
    { id: "style", label: "Template", kind: "file", optional: true },
    { id: "source", label: "Source", kind: "file", optional: false },
    { id: "extras", label: "Extra data", kind: "folder", optional: true },
  ],
};
const connected = { status: "connected", label: "<b>Reports</b>", kit, actions: [simple, detailed] };
const disconnected = { status: "disconnected" };
const run = { ...info, action: "run", kit, operation: simple.id, values: {} };
const running = { status: "running", kit, scope: "d".repeat(64), label: simple.label,
  operation: simple.id, started: 1_798_000_000 };
const view = { token: "1".repeat(32), view: { title: "Weather", revision: 1, rows: [],
  actions: [{ id: "mark", label: "Mark" }, { id: "edit", label: "Edit", input: "Location" }] } };
const cleanup = new Set<() => void>();
const settle = async () => { for (let i = 0; i < 8; ++i) await Promise.resolve(); };
const button = (text: string) => [...document.querySelectorAll("button")].find(node => node.textContent === text)!;
const panel = () => document.querySelector<HTMLElement>(".provider-tools")!;
const toggleTools = () => panel().querySelector<HTMLButtonElement>("button[aria-expanded]")!;
const pick = () => panel().querySelector<HTMLSelectElement>('[aria-label="Tool action"]')!;
const review = () => button("Review action…");
const calls = () => ipc.tools.mock.calls.map(([request]) => request);
function change(input: HTMLSelectElement | HTMLInputElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
}

function mount(component: Component = ProviderPage) {
  const root = document.body.appendChild(document.createElement("section"));
  const dispose = render(() => createComponent(component, {}), root);
  const close = () => { cleanup.delete(close); dispose(); root.remove(); };
  cleanup.add(close);
  return close;
}

beforeEach(() => {
  ipc.invoke.mockImplementation((name: string, args) => {
    if (name === "local_provider" && args.request.action === "receipt") return ipc.receipts(args.request);
    if (name === "local_provider") return ipc.tools(args.request);
    if (name === "provider_views" || name === "provider_console_views") return ipc.views(args.request);
  });
  ipc.views.mockResolvedValue(view);
  ipc.receipts.mockResolvedValue({ status: "empty" });
  ipc.tools.mockResolvedValue(connected);
  publishInstalledProviders([provider]);
});
afterEach(() => {
  for (const close of cleanup) close();
  document.body.replaceChildren();
  disconnectConsole();
  publishInstalledProviders([]);
  setExtensionsPaused(false);
  vi.restoreAllMocks();
  vi.resetAllMocks();
  vi.useRealTimers();
});

it("offers the companion only on the active installed session provider page, once per visit", async () => {
  vi.useFakeTimers();
  vi.spyOn(ui, "selected").mockReturnValue({ runId: "private-run", conversationId: "private-chat" } as Session);
  const closeTab = mount(ProviderTab);
  await settle();
  expect(panel()).toBeNull();
  closeTab();
  const other = { ...provider, id: "maple.notes", name: "Notes", generation: "d".repeat(32), session: undefined };
  publishInstalledProviders([other, provider]);
  attachConsole("e".repeat(32), [provider.id], () => {});
  mount();
  await settle();
  expect(panel()).toBeNull();
  button("Notes").click();
  await settle();
  expect(panel()).toBeNull();
  expect(calls()).toEqual([]);
  expect(ipc.receipts).not.toHaveBeenCalled();
  button("Weather").click();
  await settle();
  toggleTools().click();
  change(pick(), detailed.id);
  const draft = panel().querySelector("input")!;
  change(draft, "Porto");
  await vi.advanceTimersByTimeAsync(15_000);
  publishInstalledProviders([other, { ...provider }]);
  expect(draft.isConnected).toBe(true);
  expect(draft.value).toBe("Porto");
  expect(calls()).toEqual([info]);
  expect(ipc.receipts).toHaveBeenCalledExactlyOnceWith(receipt);
  expect(ipc.views.mock.calls.length).toBeGreaterThan(4);
  expect(JSON.stringify(ipc.views.mock.calls)).not.toContain(digest);
  setExtensionsPaused(true);
  expect(panel()).toBeNull();
});

it("starts compact on each visit, keeps a summary and preserves the form when folded", async () => {
  ipc.receipts.mockResolvedValue({ ...running, status: "done", message: "Export ready" });
  const close = mount();
  await settle();
  const trigger = toggleTools();
  expect(trigger.getAttribute("aria-expanded")).toBe("false");
  expect(trigger.textContent).toContain(connected.label);
  expect(trigger.textContent).toContain(simple.label);
  expect(trigger.textContent).toContain("Done");
  const controls = document.getElementById(trigger.getAttribute("aria-controls")!)!;
  expect(controls.hidden).toBe(true);
  expect(controls.contains(pick())).toBe(true);
  expect(panel().textContent).not.toContain("Export ready");
  trigger.click();
  expect(trigger.getAttribute("aria-expanded")).toBe("true");
  expect(controls.hidden).toBe(false);
  expect(panel().textContent).toContain("Export ready");
  change(pick(), detailed.id);
  const draft = controls.querySelector("input")!;
  change(draft, "Porto");
  change(controls.querySelector("form select")!, "Day");
  expect(review().disabled).toBe(false);
  trigger.click();
  expect(controls.hidden).toBe(true);
  expect(review().disabled).toBe(true);
  controls.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  trigger.click();
  expect(controls.querySelector("input")).toBe(draft);
  expect(draft.value).toBe("Porto");
  expect(pick().value).toBe(detailed.id);
  expect(review().disabled).toBe(false);
  expect(calls()).toEqual([info]);
  close();
  mount();
  await settle();
  expect(toggleTools().getAttribute("aria-expanded")).toBe("false");
  expect(pick().value).toBe("");
  expect(calls()).toEqual([info, info]);
});

it("labels controls, keeps picker and trust dialogs native and sends only bounded fields on explicit review", async () => {
  const cancelled = { status: "cancelled" };
  ipc.tools.mockResolvedValueOnce(disconnected).mockResolvedValueOnce(cancelled).mockResolvedValueOnce(connected)
    .mockResolvedValueOnce({ status: "done", message: "<i>Saved</i>" }).mockResolvedValueOnce(cancelled)
    .mockResolvedValueOnce(disconnected);
  mount();
  await settle();
  expect(document.getElementById(panel().getAttribute("aria-labelledby")!)?.textContent).toBe("Companion tools");
  const connect = button("Connect kit…");
  const hint = connect.getAttribute("aria-describedby")!.split(" ").map(id => document.getElementById(id)?.textContent).join(" ");
  expect(hint).toContain("SHA256SUMS");
  expect(hint).toContain("computer account permissions");
  connect.click();
  connect.click();
  await settle();
  expect(panel().querySelector("[role=status]")?.textContent).toBe("Cancelled");
  connect.focus();
  connect.click();
  await settle();
  expect(toggleTools().getAttribute("aria-expanded")).toBe("true");
  expect(document.activeElement).toBe(pick());
  expect(document.getElementById(pick().getAttribute("aria-describedby")!)?.textContent).toBe(connected.label);
  expect(panel().textContent).toContain(connected.label);
  expect(panel().querySelector("b")).toBeNull();
  change(pick(), detailed.id);
  const form = panel().querySelector("form")!;
  expect(form.getAttribute("aria-label")).toBe(detailed.label);
  expect(document.getElementById(form.getAttribute("aria-describedby")!)?.textContent).toBe(detailed.description);
  expect(form.querySelector("input[type=file]")).toBeNull();
  expect(form.textContent).toContain("Choose a folder during review");
  expect(form.textContent).toContain("Choose a file during review");
  const inputs = [...form.querySelectorAll<HTMLInputElement>("input")];
  const [city, notes, toggle, file, extras] = inputs;
  expect(inputs.every(node => !!node.closest("label")?.textContent)).toBe(true);
  expect(city.required).toBe(true);
  expect(notes.required).toBe(false);
  expect(review().disabled).toBe(true);
  change(city, "Porto");
  expect(review().disabled).toBe(true);
  change(form.querySelector("select")!, "Week");
  for (const invalid of [" x", "x\u202e", "x\u0007", "a".repeat(241)]) {
    change(notes, invalid);
    expect(notes.getAttribute("aria-invalid")).toBe("true");
    expect(document.getElementById(notes.getAttribute("aria-describedby")!)?.getAttribute("role")).toBe("alert");
    expect(review().disabled).toBe(true);
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  }
  change(notes, "");
  toggle.click();
  file.click();
  expect(extras.checked).toBe(false);
  expect(review().disabled).toBe(false);
  review().click();
  expect(review().disabled).toBe(true);
  expect(button("Disconnect").disabled).toBe(true);
  await settle();
  expect(panel().querySelector("[role=status]")?.textContent).toContain("<i>Saved</i>");
  expect(panel().querySelector("i")).toBeNull();
  expect(pick().value).toBe("");
  expect(ipc.views.mock.calls.map(([request]) => request.op)).toEqual(["view", "view"]);
  button("Disconnect").click();
  await settle();
  expect(pick()).toBeTruthy();
  button("Disconnect").click();
  await settle();
  expect(button("Connect kit…")).toBeTruthy();
  const attach = { ...info, action: "connect" };
  const disconnect = { ...info, action: "disconnect", kit };
  expect(calls()).toEqual([info, attach, attach, { ...run, operation: detailed.id, values: {
    city: "Porto", notes: "", range: "Week", daily: true, destination: true, style: true, source: true, extras: false,
  } }, disconnect, disconnect]);
});

it("holds an in-flight action across remount, refreshes the view after IPC loss and never replays either command", async () => {
  let finish!: () => void;
  ipc.tools.mockResolvedValueOnce(connected)
    .mockReturnValueOnce(new Promise((_, reject) => { finish = () => reject(new Error("/private/path")); }));
  ipc.views.mockResolvedValueOnce(view).mockRejectedValueOnce("unknown");
  const close = mount();
  await settle();
  button("Mark").click();
  await settle();
  toggleTools().click();
  change(pick(), simple.id);
  const old = panel().querySelector("form")!;
  review().click();
  close();
  mount();
  await settle();
  toggleTools().click();
  expect(pick().disabled).toBe(true);
  expect(panel().querySelector("[role=status]")?.textContent).toContain("wait for the tool");
  finish();
  await settle();
  expect(pick().disabled).toBe(false);
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("unknown");
  expect(document.body.textContent).not.toContain("/private/path");
  expect(button("Mark").disabled).toBe(true);
  change(pick(), simple.id);
  document.body.append(old);
  old.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  old.remove();
  expect(calls()).toEqual([info, run]);
  expect(ipc.views.mock.calls.map(([request]) => request.op)).toEqual(["view", "command", "view", "view"]);
  expect(button("Check outcome")).toBeTruthy();
});

it("ignores late same-installation reads and refreshes once after an overlapping guest poll", async () => {
  vi.useFakeTimers();
  let release!: () => void, finish!: () => void;
  ipc.tools.mockReturnValueOnce(new Promise(resolve => { release = () => resolve(disconnected); }))
    .mockResolvedValueOnce(connected).mockResolvedValueOnce({ status: "done" });
  ipc.views.mockResolvedValueOnce(view).mockResolvedValueOnce(view)
    .mockReturnValueOnce(new Promise(resolve => { finish = () => resolve(view); }));
  const close = mount();
  close();
  mount();
  await settle();
  release();
  await settle();
  toggleTools().click();
  change(pick(), simple.id);
  await vi.advanceTimersByTimeAsync(5_000);
  review().click();
  await settle();
  expect(ipc.views).toHaveBeenCalledTimes(3);
  finish();
  await settle();
  expect(ipc.views).toHaveBeenCalledTimes(4);
  expect(calls()).toEqual([info, info, run]);
});

it("reads the durable result independently during a run, coalesces the final check and stops at completion", async () => {
  vi.useFakeTimers();
  const done = { status: "done", message: "Export ready" };
  let finish!: () => void, release!: () => void;
  ipc.tools.mockResolvedValueOnce(connected).mockReturnValueOnce(new Promise(resolve => {
    finish = () => resolve(done);
  }));
  ipc.receipts.mockResolvedValueOnce({ status: "empty" }).mockResolvedValueOnce(running)
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(running); }))
    .mockResolvedValue({ ...running, ...done });
  mount();
  await settle();
  toggleTools().click();
  change(pick(), simple.id);
  review().click();
  await vi.advanceTimersByTimeAsync(5_000);
  expect(panel().textContent).toContain("Running");
  expect(panel().textContent).toContain("may keep running");
  expect(ipc.receipts).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(10_000);
  finish();
  await settle();
  expect(ipc.receipts).toHaveBeenCalledTimes(3);
  release();
  await settle();
  expect(panel().querySelector(".provider-tool-receipt")?.textContent).toContain("Export ready");
  expect(panel().textContent?.match(/Export ready/g)).toHaveLength(1);
  expect(panel().textContent).not.toContain("may keep running");
  expect(pick().disabled).toBe(false);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(ipc.receipts.mock.calls).toEqual([[receipt], [receipt], [receipt], [receipt]]);
  expect(calls()).toEqual([info, run]);
});

it("restores a running action after restart, then shows an unresolved result without retrying", async () => {
  vi.useFakeTimers();
  ipc.receipts.mockResolvedValueOnce(running).mockResolvedValue({ ...running, status: "unknown", message: "<i>Interrupted</i>" });
  mount();
  await settle();
  expect(toggleTools().getAttribute("aria-expanded")).toBe("false");
  expect(panel().querySelector(".provider-tool-receipt")?.closest("[hidden]")).toBeNull();
  toggleTools().click();
  expect(pick().disabled).toBe(true);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(pick().disabled).toBe(false);
  const result = panel().querySelector(".provider-tool-receipt")!;
  expect(result.textContent).toContain(simple.label);
  expect(result.textContent).toContain("Result unknown");
  expect(result.textContent).toContain("<i>Interrupted</i>");
  expect(result.querySelector("i")).toBeNull();
  expect(result.querySelector("time")?.dateTime).toBe(new Date(running.started * 1000).toISOString());
  expect(result.querySelector("details")?.textContent).toContain(running.scope);
  expect(result.querySelector("[role=alert]")?.textContent).toContain("Check its original result");
  expect(ipc.receipts).toHaveBeenCalledTimes(2);
  expect(calls()).toEqual([info]);
});

it("accepts only a bounded receipt and rechecks unreadable results only on request", async () => {
  vi.useFakeTimers();
  const malformed = [
    { status: "empty", message: "private" }, { ...running, operation: "UPPER" }, { ...running, started: -1 },
    { ...running, started: 1.5 }, { ...running, started: 253402300800 }, { ...running, label: "a".repeat(81) },
    { ...running, status: "cancelled" }, { ...running, kit: "a".repeat(63) }, { ...running, scope: "x".repeat(64) },
    { ...running, message: "a".repeat(481) }, { ...running, label: "text\u2066" },
    { ...running, message: "private\u0001" }, { ...running, path: "/private/path" },
  ];
  ipc.receipts.mockRejectedValueOnce(new Error("/private/path"));
  for (const value of malformed) ipc.receipts.mockResolvedValueOnce(value);
  mount();
  await settle();
  await vi.advanceTimersByTimeAsync(15_000);
  expect(ipc.receipts).toHaveBeenCalledOnce();
  for (let i = 0; i <= malformed.length; i++) {
    expect(panel().querySelector("[role=alert]")?.textContent).toContain("Could not read");
    expect(panel().textContent).not.toContain("private");
    button("Check result").click();
    await settle();
  }
  expect(panel().querySelector(".provider-tool-receipt")).toBeNull();
  expect(calls()).toEqual([info]);
});

it("distinguishes a preflight failure, a moved kit and a damaged connection", async () => {
  ipc.tools.mockResolvedValueOnce(connected).mockRejectedValueOnce("store").mockRejectedValueOnce("changed")
    .mockResolvedValueOnce(disconnected).mockRejectedValueOnce("damaged")
    .mockResolvedValueOnce({ status: "cancelled" }).mockResolvedValueOnce(disconnected);
  mount();
  await settle();
  toggleTools().click();
  change(pick(), simple.id);
  review().click();
  await settle();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("did not start");
  const stale = panel().querySelector("form")!;
  review().click();
  await settle();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("moved or changed");
  expect(pick()).toBeNull();
  document.body.append(stale);
  stale.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  button("Disconnect").click();
  await settle();
  button("Connect kit…").click();
  await settle();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("damaged");
  expect(button("Disconnect")).toBeUndefined();
  button("Forget connection…").click();
  await settle();
  expect(panel().textContent).toContain("Cancelled");
  button("Forget connection…").click();
  await settle();
  expect(button("Connect kit…")).toBeTruthy();
  expect(calls()).toEqual([info, run, run, { ...info, action: "disconnect", kit },
    { ...info, action: "connect" }, { ...info, action: "reset" }, { ...info, action: "reset" }]);
  expect(ipc.views).toHaveBeenCalledOnce();
});

it("ignores retired forms and reads after a provider change, replacement, disable or access expiry", async () => {
  vi.useFakeTimers();
  let release!: () => void;
  ipc.tools.mockReturnValueOnce(new Promise(resolve => { release = () => resolve(disconnected); }));
  mount();
  await settle();
  const active = { ...provider, generation: "5".repeat(32), digest: "6".repeat(64),
    session: { ...provider.session!, expires: Math.floor(Date.now() / 1000) + 2 } };
  publishInstalledProviders([active]);
  await settle();
  release();
  await settle();
  toggleTools().click();
  change(pick(), simple.id);
  const stale = panel().querySelector("form")!;
  change(pick(), detailed.id);
  change(pick(), simple.id);
  document.body.append(stale);
  stale.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  const old = button("Disconnect");
  await vi.advanceTimersByTimeAsync(2_000);
  expect(panel()).toBeNull();
  document.body.append(old);
  old.click();
  publishInstalledProviders([{ ...active, enabled: false }]);
  expect(panel()).toBeNull();
  expect(calls()).toEqual([info, { ...info, generation: active.generation, digest: active.digest }]);
});

it("recovers a stale connection explicitly without repeating a run or replacing a guest draft", async () => {
  ipc.tools.mockResolvedValueOnce(connected).mockRejectedValueOnce("stale").mockRejectedValueOnce("busy")
    .mockResolvedValueOnce(connected).mockResolvedValueOnce({ status: "unknown", message: "Check records" });
  mount();
  await settle();
  const input = document.querySelector<HTMLInputElement>("article input")!;
  change(input, "Madrid");
  toggleTools().click();
  change(pick(), simple.id);
  review().click();
  await settle();
  expect(pick()).toBeNull();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("changed");
  button("Check connection").click();
  await settle();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("busy");
  button("Check connection").click();
  await settle();
  expect(calls()).toEqual([info, run, info, info]);
  change(pick(), simple.id);
  review().click();
  await settle();
  expect(panel().querySelector("[role=alert]")?.textContent).toContain("Check records");
  expect(input.isConnected).toBe(true);
  expect(input.value).toBe("Madrid");
  expect(ipc.views).toHaveBeenCalledOnce();
});

it("fails closed on malformed connection and run responses", async () => {
  const field = detailed.fields[2];
  const withFields = (fields: unknown[]) => ({ ...connected, actions: [{ ...simple, fields }] });
  expect(validTool(connected)).toBe(true);
  for (const value of [
    null, { ...connected, path: "/private/path" }, { ...connected, kit: "a".repeat(63) },
    { ...connected, label: "a".repeat(81) }, { ...connected, actions: [simple, simple] },
    { ...connected, actions: Array.from({ length: 13 }, (_, i) => ({ ...simple, id: "a" + i })) },
    ...[{ id: "a".repeat(33) }, { id: "X" }, { label: "x\u2066" }, { description: "a".repeat(241) },
      { command: "do not show" }].map(patch => ({ ...connected, actions: [{ ...simple, ...patch }] })),
    withFields(Array.from({ length: 11 }, (_, i) => ({ ...field, id: "a" + i }))), withFields([field, field]),
    ...[{ optional: 0 }, { kind: "path" }, { id: "1" }, { label: "a\u0000" }, { choices: [] },
      { choices: ["a", "a"] }, { choices: ["a\u202e"] }, { choices: Array.from({ length: 13 }, (_, i) => "a" + i) },
      { kind: "text" }, { choices: undefined }].map(patch => withFields([{ ...field, ...patch }])),
  ]) expect(validTool(value)).toBe(false);
  ipc.tools.mockResolvedValueOnce({ ...connected, command: "do not show" }).mockResolvedValueOnce(connected)
    .mockResolvedValueOnce({ status: "done", message: "a".repeat(481) })
    .mockResolvedValueOnce({ status: "refused", message: "do not show\u2066" })
    .mockResolvedValueOnce({ status: "done", path: "/private/path" });
  mount();
  await settle();
  expect(pick()).toBeNull();
  button("Check connection").click();
  await settle();
  for (let i = 0; i < 3; i++) {
    change(pick(), simple.id);
    review().click();
    await settle();
    expect(panel().querySelector("[role=alert]")?.textContent).toContain("unknown");
    expect(panel().textContent).not.toMatch(/do not show|private|a{481}/);
  }
  expect(calls()).toEqual([info, info, run, run, run]);
});
