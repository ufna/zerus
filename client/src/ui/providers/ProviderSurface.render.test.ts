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

it("refreshes untouched prefilled inputs, protects emptied drafts and checks lost edit outcomes", async () => {
  vi.useFakeTimers();
  const binding = { provider: "cedar.edit", surface: "page", selection: null } as const;
  const snapshot = (n: number) => ({
    token: String(n).repeat(32),
    view: { title: "Journal", revision: n, rows: [], actions: [
      { id: "edit", label: "Save", input: "Entry", edit: { initial: "Entry " + n, max: 480 } },
    ] },
  });
  const calls = vi.fn().mockResolvedValueOnce(snapshot(1)).mockResolvedValueOnce(snapshot(2))
    .mockRejectedValueOnce(new Error("command reply lost")).mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce(snapshot(3));
  mockIPC(calls);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderSurface, {
    binding, current: () => true, follow: () => true, tr: text => text,
  }), root);
  try {
    await vi.advanceTimersByTimeAsync(5_001);
    const field = root.querySelector("textarea")!;
    expect(field.value).toBe("Entry 2");
    field.focus();
    field.value = "";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    field.blur();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toHaveBeenCalledTimes(2);
    const value = "🌊".repeat(480);
    field.value = value;
    field.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector("form")!.requestSubmit();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(root.querySelector("[role=alert]")?.textContent).toContain("unknown");
    root.querySelector<HTMLButtonElement>("[role=alert] button")!.click();
    await vi.advanceTimersByTimeAsync(1);
    const token = snapshot(2).token;
    expect(calls.mock.calls).toEqual([
      { op: "view", ...binding },
      { op: "view", ...binding },
      { op: "command", ...binding, token, id: "edit", value, editMax: 480 },
      { op: "outcome", ...binding, token },
      { op: "view", ...binding },
    ].map(request => ["provider_views", { request }]));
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

it("keeps the inspected ID after saving, without carrying drafts or selection across screens", async () => {
  vi.useFakeTimers();
  const binding = { provider: "cedar.plan", surface: "page", selection: null } as const;
  const snapshot = (revision: number, title = "Plan", length = 64) => ({
    token: String(revision).repeat(32),
    view: { title, revision, rows: [], actions: [{ id: "save", label: "Save", input: "Sources" }],
      graph: Array.from({ length }, (_, i) => ({
        id: "n" + (i + 1), label: `Item ${i + 1} v${revision}`, after: revision > 1 && i === 63 ? ["n1"] : [],
      })),
      graphEdit: { action: "save", max: 2, editable: length === 64 ? ["n2", "n64"] : ["n2"] },
    },
  });
  const calls = vi.fn().mockResolvedValueOnce(snapshot(1)).mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce(snapshot(2)).mockResolvedValueOnce(snapshot(3))
    .mockResolvedValueOnce(snapshot(4, "Plan", 63)).mockResolvedValueOnce(snapshot(5))
    .mockResolvedValueOnce(snapshot(6, "Other"));
  mockIPC(calls);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderSurface, {
    binding, current: () => true, tr: text => text,
  }), root);
  const selected = () => root.querySelector(".provider-inspect strong bdi")?.textContent;
  const click = (selector: string) => root.querySelector<HTMLButtonElement>(selector)!.click();
  const refresh = async () => { click(".provider-refresh"); await vi.advanceTimersByTimeAsync(1); };
  try {
    await vi.advanceTimersByTimeAsync(1);
    expect(selected()).toBe("Item 2 v1");
    click(".provider-map button:last-child");
    click(".provider-inspect > .btn");
    root.querySelector("input")!.click();
    click(".provider-edit-actions .primary");
    await vi.advanceTimersByTimeAsync(1);
    expect(calls.mock.calls[1][1].request.value).toBe("n64 n1");
    expect(selected()).toBe("Item 64 v2");
    expect(root.querySelector("fieldset")).toBeNull();
    click(".provider-inspect > .btn");
    expect(root.querySelector("input")!.checked).toBe(true);
    root.querySelector("input")!.click();
    await refresh();
    expect(selected()).toBe("Item 64 v3");
    expect(root.querySelector("fieldset")).toBeNull();
    expect(root.querySelector(".provider-related button bdi")?.textContent).toBe("Item 1 v3");
    await refresh();
    expect(selected()).toBe("Item 2 v4");
    await refresh();
    expect(selected()).toBe("Item 2 v5");
    click(".provider-map button:last-child");
    await refresh();
    expect(selected()).toBe("Item 2 v6");
    expect(calls).toHaveBeenCalledTimes(7);
  } finally {
    stop();
    root.remove();
    clearMocks();
    vi.useRealTimers();
  }
});

it("keeps a local graph edit across background refreshes and recovers one offered command by its original token", async () => {
  vi.useFakeTimers();
  const binding = { provider: "linden.audio", surface: "page", selection: null } as const;
  const token = "5".repeat(32);
  const snapshot = { token, view: {
    title: "Console", revision: 1, rows: [],
    actions: [{ id: "route", label: "Save inputs", input: "Channels" }],
    graph: [{ id: "mic", label: "Mic", after: [] }, { id: "mix", label: "Mix", after: ["mic"] }],
    graphEdit: { action: "route", max: 1, editable: ["mix"] },
  } };
  const calls = vi.fn().mockResolvedValueOnce(snapshot).mockRejectedValueOnce(new Error("lost reply"))
    .mockResolvedValueOnce({ status: "applied" }).mockResolvedValueOnce({ ...snapshot, token: "6".repeat(32) });
  mockIPC(calls);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderSurface, {
    binding, current: () => true, follow: () => true, tr: text => text,
  }), root);
  try {
    await vi.advanceTimersByTimeAsync(1);
    root.querySelector<HTMLButtonElement>(".provider-inspect > .btn")!.click();
    const box = root.querySelector<HTMLInputElement>("input[type=checkbox]")!;
    box.click();
    root.querySelector<HTMLButtonElement>(".provider-refresh")!.focus();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(calls).toHaveBeenCalledTimes(1);
    expect(box.checked).toBe(false);
    const save = root.querySelector<HTMLButtonElement>(".provider-edit-actions .primary")!;
    save.click();
    save.click();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toHaveBeenCalledTimes(2);
    expect(save.disabled).toBe(true);
    root.querySelector<HTMLButtonElement>("[role=alert] button")!.click();
    await vi.advanceTimersByTimeAsync(1);
    expect(calls.mock.calls).toEqual([
      { op: "view", ...binding },
      { op: "command", ...binding, token, id: "route", value: "mix" },
      { op: "outcome", ...binding, token },
      { op: "view", ...binding },
    ].map(request => ["provider_views", { request }]));
    expect(root.querySelector("fieldset")).toBeNull();
  } finally {
    stop();
    root.remove();
    clearMocks();
    vi.useRealTimers();
  }
});
