// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import { ProviderSurface } from "./ProviderSurface";

it("reconciles a timed-out action on the original tab while rendering a different selection", async () => {
  const first = { provider: "cedar.notes", surface: "tab", selection: "1".repeat(32) } as const;
  const next = { ...first, selection: "2".repeat(32) };
  const token = "3".repeat(32);
  const view = { title: "Notes", revision: 1, rows: [], actions: [{ id: "mark", label: "Mark" }] };
  let timeout!: () => void;
  const pending = new Promise((_, reject) => {
    timeout = () => reject(new DOMException("Native request timed out", "TimeoutError"));
  });
  const calls = vi.fn()
    .mockResolvedValueOnce({ token, view })
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token: "4".repeat(32), view });
  mockIPC(calls);
  const root = document.body.appendChild(document.createElement("div"));
  let selected = first.selection;
  const mount = (binding: typeof first) => render(() => createComponent(ProviderSurface, {
    binding, current: () => selected === binding.selection, tr: text => text,
  }), root);
  const action = () => root.querySelector<HTMLButtonElement>(".provider-actions button");
  let stop = mount(first);
  try {
    await vi.waitFor(() => expect(action()).toBeTruthy());
    action()!.click();
    selected = next.selection;
    stop();
    stop = mount(next);
    expect(root.querySelector("article")).toBeNull();
    timeout();
    await vi.waitFor(() => expect(root.querySelector("[role=alert]")).toBeTruthy());
    root.querySelector<HTMLButtonElement>("[role=alert] button")!.click();
    await vi.waitFor(() => expect(action()?.disabled).toBe(false));
    selected = first.selection;
    action()!.click(); // A queued click after selection changed has no authority.
    expect(calls.mock.calls).toEqual([
      { op: "view", ...first },
      { op: "command", ...first, token, id: "mark" },
      { op: "outcome", ...first, token },
      { op: "view", ...next },
    ].map(request => ["provider_views", { request }]));
  } finally {
    stop();
    root.remove();
    clearMocks();
  }
});

it("follows visible session progress without interrupting drafts or reusing an old command ticket", async () => {
  vi.useFakeTimers();
  const binding = { provider: "cedar.flow", surface: "page", selection: null } as const;
  const snapshot = (n: number) => ({
    token: String(n).repeat(32),
    view: { title: "Flow", revision: n, rows: [{ label: "Total", value: String(n) }],
      actions: [{ id: "add", label: "Add", input: "Name" }, { id: "stop", label: "Stop" }] },
  });
  let release!: () => void;
  const calls = vi.fn()
    .mockResolvedValueOnce(snapshot(1))
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(snapshot(2)); }))
    .mockRejectedValueOnce(new Error("busy"))
    .mockResolvedValueOnce(snapshot(3))
    .mockRejectedValueOnce(new Error("command reply lost"));
  mockIPC(calls);
  let visible = true;
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderSurface, {
    binding, current: () => true, follow: () => visible, tr: text => text,
  }), root);
  try {
    await vi.advanceTimersByTimeAsync(1);
    const input = root.querySelector("input")!;
    expect(root.querySelector("dd")?.textContent).toBe("1");
    input.focus();
    await vi.advanceTimersByTimeAsync(5_000);
    input.value = "Still editing";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.blur();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(root.querySelector("input")!.value).toBe("Still editing");
    input.value = "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    visible = false;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toHaveBeenCalledTimes(1);
    visible = true;
    await vi.advanceTimersByTimeAsync(15_000);
    expect(calls).toHaveBeenCalledTimes(2);
    expect(root.querySelector("dd")?.textContent).toBe("1");
    expect(input.disabled).toBe(true);
    release();
    await vi.advanceTimersByTimeAsync(1);
    expect(root.querySelector("dd")?.textContent).toBe("2");
    await vi.advanceTimersByTimeAsync(5_000);
    expect(root.querySelector("dd")?.textContent).toBe("2");
    await vi.advanceTimersByTimeAsync(5_000);
    expect(root.querySelector("dd")?.textContent).toBe("3");
    root.querySelector<HTMLButtonElement>(".provider-actions > button")!.click();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(root.querySelector("[role=alert]")?.textContent).toContain("unknown");
    expect(calls).toHaveBeenCalledTimes(5);
    expect(calls).toHaveBeenLastCalledWith("provider_views", {
      request: { op: "command", ...binding, token: snapshot(3).token, id: "stop" },
    });
  } finally {
    stop();
    root.remove();
    clearMocks();
    vi.useRealTimers();
  }
});

it("leaves display tools idle and stops following a retired surface", async () => {
  vi.useFakeTimers();
  const calls = vi.fn().mockResolvedValue({
    token: "1".repeat(32), view: { title: "Plain", revision: 1, rows: [], actions: [] },
  });
  mockIPC(calls);
  const root = document.body.appendChild(document.createElement("div"));
  const mount = (follow?: () => boolean) => render(() => createComponent(ProviderSurface, {
    binding: { provider: "cedar.plain", surface: "page", selection: null },
    current: () => true, follow, tr: text => text,
  }), root);
  const display = mount();
  try {
    await vi.advanceTimersByTimeAsync(30_000);
    expect(calls).toHaveBeenCalledTimes(1);
    display();
    const board = mount(() => true);
    await vi.advanceTimersByTimeAsync(5_001);
    board();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(calls).toHaveBeenCalledTimes(3);
  } finally {
    display();
    root.remove();
    clearMocks();
    vi.useRealTimers();
  }
});
