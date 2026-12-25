// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import * as bridge from "../../bridge";
import { closeMediaViewer, mediaTile, mediaViewer } from "../../store/media";
import { MediaStrip } from "./MediaViewer";

it("remounts a cached missing tool picture without observing a missing button and follows an explicit retry", async () => {
  const scope = { sessionKey: "\nrun:test", machine: "local", computer: "", cwd: "/work" };
  const path = "/work/shot.png";
  const observed = new Map<Element, () => void>();
  vi.stubGlobal("IntersectionObserver", class {
    constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
    private target?: Element;
    observe(target: Element) {
      if (!(target instanceof Element)) throw new TypeError("Expected Element");
      this.target = target;
      observed.set(target, () => this.callback([{ isIntersecting: true }]));
    }
    disconnect() { if (this.target) observed.delete(this.target); }
  });
  vi.spyOn(bridge, "onSessionMedia").mockResolvedValue(() => {});
  const read = vi.spyOn(bridge, "sessionMedia").mockImplementation(async (request, _computer, href, _key, open) => ({
    request, kind: "image", name: href, size: 12, detail: "",
    state: open ? "ready" : "error", code: open ? "" : "missing", token: open ? "a".repeat(32) : "",
  }));
  const [tools, setTools] = createSignal([path]);
  const [reply, setReply] = createSignal<string[]>([]);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => [
    createComponent(MediaStrip, { scope, quiet: true, get refs() { return tools(); } }),
    createComponent(MediaStrip, { scope, get refs() { return reply(); } }),
  ], root);
  try {
    expect(read).not.toHaveBeenCalled();
    observed.get(root.querySelector("button")!)!();
    await vi.waitFor(() => expect(mediaTile(scope, path)?.code).toBe("missing"));
    expect(root.querySelector("button")).toBeNull();
    setTools([]);
    setTools([path]);
    expect(observed.size).toBe(0);
    expect(root.querySelector("button")).toBeNull();
    expect(read).toHaveBeenCalledOnce();

    // The same path on a reply still presents a manual retry. Both strips
    // should own observers again once the missing result is replaced.
    setReply([path]);
    expect(observed.size).toBe(1);
    root.querySelector("button")!.click();
    await vi.waitFor(() => expect(mediaViewer()?.token).toBe("a".repeat(32)));
    expect(read.mock.calls.map(call => call[4])).toEqual([false, true]);
    expect(observed.size).toBe(2);
  } finally {
    stop();
    root.remove();
    closeMediaViewer();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
  expect(observed.size).toBe(0);
});
