// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { applyBatch } from "../../store/catalog";
import { rowOut } from "../../store/testing";
import { setSelectedKey } from "../../store/ui";
import { emptyBatch } from "../../types";
import { Composer } from "./Composer";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  setSelectedKey(undefined);
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("fits before first paint and uses the latest toolbar width on resize", () => {
  applyBatch({ ...emptyBatch(), upserts: [rowOut("", 42)] });
  setSelectedKey("\nrun:42");
  let resize!: () => void;
  vi.stubGlobal("ResizeObserver", class {
    constructor(private callback: () => void) {}
    observe(target: HTMLElement) {
      if (target.matches(".cmp-activity-row")) resize = this.callback;
    }
    unobserve() {}
    disconnect() {}
  });
  const frames = new Map<number, FrameRequestCallback>();
  let id = 0;
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => { frames.set(++id, run); return id; });
  vi.stubGlobal("cancelAnimationFrame", (key: number) => frames.delete(key));
  const host = document.createElement("div");
  document.body.append(host);
  let width = 0, reads = 0;
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function(this: HTMLElement) {
    if (this.matches(".session-composer")) reads++;
    return width;
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function(this: HTMLElement) {
    // The full status includes the live tool caption. The compact one hides it.
    const size = this.matches(".cmp-activity-row") ? width : this.matches(".cmp-activity-controls") ? 120
      : this.matches(".cmp-session-status") ? (this.closest(".compact") ? 80 : 360) : 0;
    return new DOMRect(0, 0, size, 24);
  });
  dispose = render(() => createComponent(Composer, {}), host);
  expect(reads).toBe(0);
  resize(); // Initially hidden
  width = 712;
  resize();
  expect(host.querySelector(".inline-activity")).toBeNull();
  width = 525;
  resize();
  width = 328;
  resize();
  expect(frames.size).toBe(1);
  for (const [key, run] of frames) { frames.delete(key); run(0); }
  expect(host.querySelector(".compact.stacked.narrow-status .inline-activity")).toBeTruthy();
  resize();
  dispose();
  dispose = undefined;
  expect(frames.size).toBe(0);
});
