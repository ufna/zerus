// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import type { ActivityEvent } from "../../types";
import type { ActivitySource } from "../../store/activitySource";
import { ActivityView } from "./Activity";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("attaches the real virtualizer when the first transcript rows arrive", () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  const measured = vi.fn();
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function(this: HTMLElement) {
    if (this.classList.contains("act-scroll")) measured();
    return 800;
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(400);
  const [rows, setRows] = createSignal<ActivityEvent[]>([]);
  const source: ActivitySource = {
    target: () => ({ id: "opening" }), events: rows, loaded: () => !!rows().length,
    loadOlder: vi.fn(), readOnly: true, summary: () => undefined, loadingOlder: () => false,
    olderDone: () => true, ended: () => false, error: () => undefined,
  };
  const host = document.createElement("div");
  document.body.append(host);
  dispose = render(() => createComponent(ActivityView, { source }), host);
  expect(host.querySelector(".act-scroll")).toBeTruthy();
  expect(measured).not.toHaveBeenCalled();
  setRows([{ seq: 1, type: "AgentMessage", source: "codex_transcript", detail: "First reply", at: 1793000000 }]);
  expect(measured).toHaveBeenCalled();
  expect(host.querySelector(".act-virtual-row")).toBeTruthy();
});
