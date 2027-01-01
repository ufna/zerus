// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { disconnectConsole } from "../../extensions/providerConsole";
import { ProviderConsole } from "./ProviderConsole";
import { ProviderSurface } from "./ProviderSurface";
import { retireProvider } from "./provider";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke }));
const connect = "provider_console_connect", display = "provider_console_views", close = "provider_console_disconnect";
const choose = "Connect local console…";
const provider = "cedar.notes", second = "maple.forecast";
const connection = "a".repeat(32), token = "1".repeat(32);
const socket = { connection, providers: [provider] };
const page = { provider, surface: "page", selection: null } as const;
const read = { op: "view", ...page };
const mark = { op: "command", ...page, token, id: "mark" };
const outcome = { op: "outcome", ...page, token };
const snapshot = {
  token, view: { revision: 1, title: "Notes", rows: [], actions: [{ id: "mark", label: "Mark" }] },
};
const applied = { status: "applied" };
const tr = (text: string) => text;
const tick = () => new Promise<void>(resolve => setTimeout(resolve, 0));
const button = (root: HTMLElement, label: string) =>
  [...root.querySelectorAll("button")].find(node => node.textContent?.trim() === label);
async function click(root: HTMLElement, label: string) {
  const target = button(root, label);
  expect(target?.disabled, label).toBe(false);
  target!.click();
  await tick();
}

const cleanup = new Set<() => void>();
function mount(installed = false) {
  const root = document.body.appendChild(document.createElement("div"));
  const dispose = render(() => installed
    ? createComponent(ProviderSurface, { binding: page, current: () => true, tr })
    : createComponent(ProviderConsole, { tr }), root);
  function stop() {
    cleanup.delete(stop);
    dispose();
    root.remove();
  }
  cleanup.add(stop);
  return { root, stop };
}

beforeEach(() => { invoke.mockResolvedValue(undefined); });
afterEach(() => {
  for (const stop of cleanup) stop();
  disconnectConsole();
  retireProvider(provider);
  invoke.mockReset();
});

it("keeps installed and console receipts separate even for identical provider IDs and tokens", async () => {
  invoke.mockResolvedValueOnce(snapshot).mockRejectedValueOnce(new Error("lost"))
    .mockResolvedValueOnce(socket).mockResolvedValueOnce(snapshot).mockRejectedValueOnce(new Error("lost"))
    .mockResolvedValueOnce(applied).mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce(applied).mockResolvedValueOnce(snapshot);
  const installed = mount(true);
  await tick();
  await click(installed.root, "Mark");
  const { root, stop } = mount();
  await click(root, choose);
  await click(root, "Mark");
  await click(root, "Check outcome");
  expect(button(root, "Mark")?.disabled).toBe(false);
  expect(button(installed.root, "Mark")?.disabled).toBe(true);
  await click(installed.root, "Check outcome");
  await click(root, "Disconnect");
  stop();
  expect(invoke.mock.calls).toEqual([
    ["provider_views", { request: read }], ["provider_views", { request: mark }],
    [connect], ...[read, mark, outcome, read].map(request => [display, { connection, request }]),
    ["provider_views", { request: outcome }], ["provider_views", { request: read }],
    [close, { connection }],
  ]);
});

it("keeps the original outcome ticket across provider changes and discards the old offer", async () => {
  invoke.mockResolvedValueOnce({ connection, providers: [provider, second] })
    .mockResolvedValueOnce(snapshot).mockRejectedValueOnce(new Error("lost"))
    .mockResolvedValueOnce(snapshot).mockResolvedValueOnce({ ...snapshot, token: "2".repeat(32) })
    .mockResolvedValueOnce(applied).mockResolvedValueOnce(snapshot);
  const { root } = mount();
  await click(root, choose);
  await click(root, "Mark");
  await click(root, second);
  const old = button(root, "Mark")!;
  expect(old.disabled).toBe(false);
  await click(root, provider);
  old.click();
  await click(root, "Check outcome");
  expect(invoke.mock.calls.slice(1)).toEqual([read, mark, { ...read, provider: second }, read, outcome, read]
    .map(request => [display, { connection, request }]));
});

it("ignores an earlier page's late view and its unresolved command", async () => {
  let release!: () => void;
  const delayed = new Promise(resolve => {
    release = () => resolve({ ...snapshot, unresolved: { surface: "page", selection: null, token: "3".repeat(32) } });
  });
  const forecast = { token: "2".repeat(32), view: { ...snapshot.view, title: "Forecast" } };
  invoke.mockResolvedValueOnce({ connection, providers: [provider, second] })
    .mockReturnValueOnce(delayed).mockResolvedValueOnce(forecast)
    .mockResolvedValueOnce(applied).mockResolvedValueOnce(forecast);
  const { root } = mount();
  await click(root, choose);
  await click(root, second);
  release();
  await tick();
  expect(root.querySelector("article h3")?.textContent).toBe("Forecast");
  await click(root, "Mark");
  const next = { ...read, provider: second };
  expect(invoke.mock.calls.slice(1)).toEqual([read, next, { ...mark, provider: second, token: forecast.token }, next]
    .map(request => [display, { connection, request }]));
});

it("does not give a new connection a late receipt from the preceding panel", async () => {
  let release!: () => void;
  const pending = new Promise((_, reject) => { release = () => reject(new Error("lost")); });
  const replacement = { ...socket, connection: "b".repeat(32) };
  invoke.mockResolvedValueOnce(socket).mockResolvedValueOnce(snapshot).mockReturnValueOnce(pending)
    .mockResolvedValueOnce(undefined).mockResolvedValueOnce(replacement).mockResolvedValueOnce(snapshot);
  const prior = mount();
  await click(prior.root, choose);
  await click(prior.root, "Mark");
  prior.stop();
  disconnectConsole();
  const { root, stop } = mount();
  await click(root, choose);
  release();
  await tick();
  expect(button(root, "Check outcome")).toBeUndefined();
  expect(button(root, "Mark")?.disabled).toBe(false);
  await click(root, "Disconnect");
  stop();
  expect(invoke.mock.calls).toEqual([
    [connect], [display, { connection, request: read }], [display, { connection, request: mark }],
    [close, { connection }], [connect], [display, { connection: replacement.connection, request: read }],
    [close, { connection: replacement.connection }],
  ]);
});

it("releases a connection if the folder chooser completes after leaving Settings", async () => {
  let release!: () => void;
  invoke.mockReturnValueOnce(new Promise(resolve => { release = () => resolve(socket); }));
  const { root, stop } = mount();
  await click(root, choose);
  stop();
  release();
  await tick();
  expect(invoke.mock.calls).toEqual([[connect], [close, { connection }]]);
});

it("does not open a surface after cancellation or invalid native discovery", async () => {
  const { root } = mount();
  for (const result of [null, { ...socket, connection: "F".repeat(32) }, { ...socket, path: "/private/console" },
    ...[[], [provider, provider], ["bad"], ["a.b", "b.c", "c.d", "d.e", "e.f"]]
      .map(providers => ({ connection, providers }))]) {
    invoke.mockResolvedValueOnce(result);
    await click(root, choose);
    expect(root.textContent).not.toContain("/private/console");
    expect(button(root, "Disconnect")).toBeUndefined();
    if (result?.connection === connection) expect(invoke).toHaveBeenLastCalledWith(close, { connection });
  }
  expect(invoke.mock.calls.some(([op]) => op === display || op === "provider_views")).toBe(false);
});

it("recovers a page command on the connection that supplied it", async () => {
  const unresolved = { token: "3".repeat(32), surface: "page", selection: null };
  invoke.mockResolvedValueOnce(socket).mockResolvedValueOnce({ ...snapshot, unresolved })
    .mockResolvedValueOnce(applied).mockResolvedValueOnce(snapshot);
  const { root } = mount();
  await click(root, choose);
  expect(button(root, "Mark")?.disabled).toBe(true);
  await click(root, "Check outcome");
  expect(invoke.mock.calls.slice(1)).toEqual([read, { ...outcome, token: unresolved.token }, read]
    .map(request => [display, { connection, request }]));
});

it("blocks on a session outcome until a fresh page confirms that the tab was settled elsewhere", async () => {
  const unresolved = { token: "2".repeat(32), surface: "tab", selection: "member." + "4".repeat(32) };
  invoke.mockResolvedValueOnce(socket).mockResolvedValueOnce({ ...snapshot, unresolved })
    .mockResolvedValueOnce({ ...snapshot, token: "3".repeat(32) });
  const { root } = mount();
  await click(root, choose);
  expect(button(root, "Check outcome")).toBeUndefined();
  expect(button(root, "Mark")?.disabled).toBe(true);
  expect(root.textContent).not.toContain(unresolved.selection);
  await click(root, "Refresh");
  expect(button(root, "Mark")?.disabled).toBe(false);
  expect(invoke.mock.calls).toEqual([[connect], [display, { connection, request: read }],
    [display, { connection, request: read }]]);
});
