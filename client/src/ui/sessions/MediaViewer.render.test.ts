// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import * as bridge from "../../bridge";
import { closeMediaViewer, mediaTile, mediaViewer, openMedia } from "../../store/media";
import { MediaStrip, MediaViewerDialog } from "./MediaViewer";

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

it("copies the open image grant from the footer, modal context menu and keyboard without closing it", async () => {
  const scope = { sessionKey: "peer\nrun:picture", machine: "Studio", computer: "peer", cwd: "/work" };
  const path = "/work/preview.jpg";
  vi.spyOn(bridge, "onSessionMedia").mockResolvedValue(() => {});
  const read = vi.spyOn(bridge, "sessionMedia").mockImplementation(async (request) => ({
    request, kind: "image", name: "preview.jpg", size: 12, detail: "", state: "ready", code: "", token: "a".repeat(32),
  }));
  const copy = vi.spyOn(bridge, "sessionMediaCopyImage").mockResolvedValue(undefined);
  const external = vi.spyOn(bridge, "sessionMediaExternal").mockResolvedValue(undefined);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(MediaViewerDialog, {}), root);
  const key = (el: Element, options: KeyboardEventInit) => el.dispatchEvent(new KeyboardEvent("keydown", {
    key: "c", code: "KeyC", bubbles: true, cancelable: true, ...options,
  }));
  try {
    openMedia(scope, path);
    await vi.waitFor(() => expect(root.querySelector("dialog[open]")).toBeTruthy());
    const button = root.querySelector<HTMLButtonElement>("[data-media-copy]")!;
    expect(button.disabled).toBe(true);
    const img = root.querySelector("img")!;
    img.dispatchEvent(new Event("load"));
    expect(button.disabled).toBe(false);
    button.click();
    expect(key(button, { ctrlKey: true })).toBe(false);
    expect(copy).toHaveBeenCalledOnce();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toBe("Copied"));
    const context = () => img.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(context()).toBe(false);
    const popup = root.querySelector("dialog[open] dialog[open]")!;
    popup.dispatchEvent(new Event("cancel", { cancelable: true }));
    expect(root.querySelector("dialog[open] dialog")).toBeNull();
    expect(mediaViewer()?.name).toBe("preview.jpg");
    context();
    root.querySelector<HTMLButtonElement>('[role="menuitem"]')!.click();
    await vi.waitFor(() => expect(button.disabled).toBe(false));
    expect(copy).toHaveBeenCalledTimes(2);
    expect(key(button, { ctrlKey: true, key: "с" })).toBe(false);
    await vi.waitFor(() => expect(button.disabled).toBe(false));
    expect(key(button, { metaKey: true })).toBe(false);
    await vi.waitFor(() => expect(button.disabled).toBe(false));
    expect(key(button, { ctrlKey: true, shiftKey: true })).toBe(true);
    expect(key(button, { ctrlKey: true, repeat: true })).toBe(false);
    expect(button.dispatchEvent(new Event("copy", { bubbles: true, cancelable: true }))).toBe(false);
    await vi.waitFor(() => expect(button.disabled).toBe(false));
    expect(copy.mock.calls).toEqual(Array(5).fill(["a".repeat(32)]));
    expect(read).toHaveBeenCalledOnce();
    root.querySelector<HTMLButtonElement>("[data-media-external]")!.click();
    expect(external).toHaveBeenCalledWith("a".repeat(32));
    copy.mockRejectedValueOnce("changed");
    button.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("Reopen"));
    closeMediaViewer();
    expect(key(root, { ctrlKey: true })).toBe(true);
    openMedia(scope, path);
    await vi.waitFor(() => expect(root.querySelector("img")).toBeTruthy());
    expect(read).toHaveBeenCalledTimes(2);
    expect(copy).toHaveBeenCalledTimes(6);
    root.querySelector("img")!.dispatchEvent(new Event("error"));
    expect(root.querySelector<HTMLButtonElement>("[data-media-copy]")!.disabled).toBe(true);
  } finally {
    closeMediaViewer();
    stop();
    root.remove();
    vi.restoreAllMocks();
  }
});
