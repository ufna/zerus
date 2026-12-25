// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { mockIPC } from "@tauri-apps/api/mocks";
import { expect, it, vi } from "vitest";
import * as registry from "../../extensions/registry";
import { settingsReady } from "../../store/settings";
import * as api from "./api";
import AnalyticsScreen from "./AnalyticsScreen";

const { imported, terminate, postMessage } = vi.hoisted(() => ({
  imported: vi.fn(), terminate: vi.fn(), postMessage: vi.fn(),
}));
vi.mock("./TokenUsage", async original => {
  imported();
  return original();
});
vi.mock("./usage.worker?worker", () => ({
  default: class {
    terminate = terminate;
    postMessage = postMessage;
  },
}));

it("keeps a disabled report unloaded, ignores stale profile links and stops a pending read when disabled", async () => {
  await settingsReady;
  await registry.setExtensionEnabled("analytics.tokens", false);
  const [ready, setReady] = createSignal(false);
  vi.spyOn(registry, "extensionsReady").mockImplementation(ready);
  let resolve!: (value: string) => void;
  const pending = new Promise<string>(done => { resolve = done; });
  const read = vi.spyOn(api, "report").mockReturnValue(pending);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(AnalyticsScreen, {
    profile: { id: "p", provider: "codex", label: "Example", machine: "Remote", host: "peer" },
  }), root);
  const tabs = () => [...root.querySelectorAll<HTMLButtonElement>(".tu-nav .tu-segment button")];
  const selected = () => tabs().find(el => el.getAttribute("aria-pressed") === "true")?.textContent;
  try {
    expect(tabs()).toHaveLength(0);
    setReady(true);
    expect(tabs().map(el => el.textContent)).toEqual(["Activity", "Reliability", "Voice"]);
    expect(selected()).toBe("Activity");
    expect(root.querySelector(".tu-scope")?.textContent).not.toContain("peer");
    tabs()[1].click();
    await registry.setExtensionEnabled("analytics.tokens", true);
    expect(selected()).toBe("Reliability");
    expect(tabs()[0].textContent).toBe("Tokens");
    expect(imported).not.toHaveBeenCalled();
    tabs()[0].click();
    await vi.waitFor(() => expect(read).toHaveBeenCalledOnce());
    expect(read.mock.calls[0][0]).toBe("");
    await registry.setExtensionEnabled("analytics.tokens", false);
    expect(selected()).toBe("Activity");
    expect(terminate).toHaveBeenCalledOnce();
    resolve("late");
    await pending;
    expect(postMessage).not.toHaveBeenCalled();
    expect(root.querySelector(".tu-initial")).toBeNull();
  } finally {
    stop();
    root.remove();
    vi.restoreAllMocks();
    await registry.setExtensionEnabled("analytics.tokens", true);
  }
});

it("keeps all-off Analytics idle, retires the last listener and restores the requested report", async () => {
  await settingsReady;
  const ids = ["analytics.tokens", "analytics.activity", "analytics.reliability", "analytics.voice"] as const;
  const enable = registry.setExtensionEnabled;
  for (const id of ids) await enable(id, false);
  const open = vi.spyOn(await import("../screens/settings/sections"), "openSettings").mockImplementation(() => {});
  const tokenRead = vi.spyOn(api, "report");
  let notify!: (e: { payload: { refresh: boolean } }) => void;
  let finish!: () => void;
  const waiting = new Promise<void>(resolve => { finish = resolve; });
  const invoke = vi.fn(async (name: string, args?: Record<string, unknown>) => {
    if (name === "plugin:event|listen") return 1;
    if (name === "analytics_refresh") await waiting;
    return { ...args, busy: true, peers: ["peer"], peer_limit: false };
  });
  const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command);
  vi.stubGlobal("__TAURI_INTERNALS__", {
    transformCallback(callback: typeof notify) { notify = callback; return 1; }, invoke,
  });
  vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", { unregisterListener: () => {} });
  const timer = vi.spyOn(globalThis, "setInterval");
  const clear = vi.spyOn(globalThis, "clearInterval");
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(AnalyticsScreen, {
    profile: { id: "p", provider: "codex", label: "Example", machine: "Remote", host: "peer" },
  }), root);
  const selected = () => root.querySelector(".tu-segment [aria-pressed=true]")?.textContent;
  try {
    expect(root.querySelector(".tu-scope")).toBeNull();
    const actions = root.querySelectorAll<HTMLButtonElement>(".an-disabled button");
    expect([...actions].map(b => b.textContent)).toEqual(["Extensions", "Storage"]);
    actions[0].click(); actions[1].click();
    await vi.waitFor(() => expect(open.mock.calls).toEqual([["extensions"], ["files"]]));
    expect(invoke.mock.calls.filter(([name]) => name.startsWith("analytics_"))).toEqual([]);
    expect(calls("plugin:event|listen")).toHaveLength(0);
    expect(timer.mock.calls.some(([, ms]) => ms === 60_000)).toBe(false);
    await enable("analytics.reliability", true);
    await vi.waitFor(() => expect(calls("analytics_refresh")).toHaveLength(1));
    expect(calls("analytics_refresh")[0][1]?.selection).toBe("");
    expect(selected()).toBe("Reliability");
    expect(root.querySelector(".tu-scope")?.textContent).not.toContain("peer");
    const table = root.querySelector("table");
    expect(table).toBeTruthy();
    root.querySelector<HTMLButtonElement>(".tu-segment button")!.click();
    await enable("analytics.activity", true);
    expect(selected()).toBe("Reliability");
    await enable("analytics.reliability", false);
    expect(selected()).toBe("Activity");
    await enable("analytics.reliability", true);
    expect(selected()).toBe("Reliability");
    expect(root.querySelector("table")).toBe(table);
    expect(calls("analytics_refresh")).toHaveLength(1);
    expect(calls("analytics_view")).toHaveLength(1);
    expect(calls("plugin:event|listen")).toHaveLength(1);
    const interval = timer.mock.calls.findIndex(([, ms]) => ms === 60_000);
    expect(interval).toBeGreaterThanOrEqual(0);
    await enable("analytics.activity", false);
    await enable("analytics.reliability", false);
    expect(root.querySelector(".an-disabled")).toBeTruthy();
    expect(clear).toHaveBeenCalledWith(timer.mock.results[interval].value);
    await vi.waitFor(() => expect(calls("plugin:event|unlisten")).toHaveLength(1));
    const previous = notify;
    previous({ payload: { refresh: true } });
    finish();
    await waiting;
    await Promise.resolve();
    expect(calls("analytics_view")).toHaveLength(1);
    expect(calls("analytics_rows")).toHaveLength(0);
    expect(calls("analytics_configure_answer")).toHaveLength(0);
    expect(calls("analytics_purge")).toHaveLength(0);
    await enable("analytics.voice", true);
    await vi.waitFor(() => expect(calls("analytics_refresh")).toHaveLength(2));
    expect(selected()).toBe("Voice");
    expect(tokenRead).not.toHaveBeenCalled();
  } finally {
    finish();
    stop();
    root.remove();
    await Promise.resolve();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    for (const id of ids) await enable(id, true);
  }
});

it("revalidates an explicit SSH selection before restarting the first report after all were disabled", async () => {
  await settingsReady;
  const disabled = ["analytics.tokens", "analytics.voice", "analytics.reliability"] as const;
  for (const id of disabled) await registry.setExtensionEnabled(id, false);
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", {});
  const refresh = vi.fn();
  let restore = false, finish!: () => void;
  const pending = new Promise<void>(resolve => { finish = resolve; });
  mockIPC(async (name, args) => {
    if (name === "analytics_refresh") refresh(args);
    if (name === "analytics_view" && restore) await pending;
    return { ...args, busy: false, peers: restore ? [] : ["peer"], peer_limit: false };
  }, { shouldMockEvents: true });
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(AnalyticsScreen, {}), root);
  try {
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());
    root.querySelector<HTMLButtonElement>(".tu-scope")!.click();
    await vi.waitFor(() => expect(document.querySelectorAll(".tu-sources button")).toHaveLength(3));
    document.querySelectorAll<HTMLButtonElement>(".tu-sources button")[2].click();
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(2));
    expect(refresh).toHaveBeenLastCalledWith(expect.objectContaining({ selection: "peer" }));
    await registry.setExtensionEnabled("analytics.activity", false);
    restore = true;
    await registry.setExtensionEnabled("analytics.activity", true);
    expect(root.querySelector(".an-heading")).toBeNull();
    expect(refresh).toHaveBeenCalledTimes(2);
    finish();
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(3));
    expect(refresh).toHaveBeenLastCalledWith(expect.objectContaining({ selection: "" }));
  } finally {
    finish();
    stop();
    root.remove();
    vi.unstubAllGlobals();
    for (const id of [...disabled, "analytics.activity"] as const) await registry.setExtensionEnabled(id, true);
  }
});
