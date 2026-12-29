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
