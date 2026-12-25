import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { createTaskFiles, taskFileCard, type TaskFileCardPort } from "./taskFiles";
import type { Fetched, TaskFileSource } from "../types";

const source = (file: number, sha = "a".repeat(64)): TaskFileSource => ({
  entry: null, file, meta: { name: `f${file}.png`, mime: "image/png", reference: "", size: 3, sha256: sha },
});
const copy = (name: string): Fetched => ({ path: `cache/x/${name}`, name, mime: "image/png", bytes: 3, thumbnail: true });
const tick = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };

describe("task files read on their own", () => {
  it("two cards of one file share one read, and a later open reads it again", async () => {
    const read = vi.fn().mockResolvedValue(copy("f1.png"));
    const files = createTaskFiles(read);
    const [a, b] = [files.read("p1", "t1", source(1)), files.read("p1", "t1", source(1))];
    expect(await a).toEqual(await b);
    expect(read).toHaveBeenCalledOnce();
    await files.read("p1", "t1", source(1));
    expect(read).toHaveBeenCalledTimes(2);
  });
  it("does not coalesce changed source metadata even when the file number and hash match", async () => {
    const read = vi.fn().mockResolvedValue(copy("f1.png"));
    const files = createTaskFiles(read);
    const original = source(1);
    const changed = { ...original, meta: { ...original.meta, reference: "replacement" } };
    await Promise.all([files.read("p1", "t1", original), files.read("p1", "t1", changed)]);
    expect(read).toHaveBeenCalledTimes(2);
  });
  it("previews take turns, and a card no longer shown reads nothing", async () => {
    const finish: ((file: Fetched) => void)[] = [];
    const read = vi.fn(() => new Promise<Fetched>((resolve) => { finish.push(resolve); }));
    const files = createTaskFiles(read);
    const first = vi.fn(), hidden = vi.fn(), third = vi.fn();
    files.preview("p1", "t1", source(1, "1".repeat(64)), first);
    const remove = files.preview("p1", "t1", source(2, "2".repeat(64)), hidden);
    files.preview("p1", "t1", source(3, "3".repeat(64)), third);
    await tick();
    expect(read).toHaveBeenCalledOnce();
    remove();
    finish[0](copy("f1.png"));
    await tick();
    expect(first).toHaveBeenCalledExactlyOnceWith(copy("f1.png"));
    expect(hidden).not.toHaveBeenCalled();
    expect(read).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenLastCalledWith("p1", "t1", source(3, "3".repeat(64)));
    finish[1](copy("f3.png"));
    await tick();
    expect(third).toHaveBeenCalledExactlyOnceWith(copy("f3.png"));
  });
  it("a failed preview does not hold up the next", async () => {
    const read = vi.fn().mockRejectedValueOnce(new Error("This attachment changed. Refresh this task.")).mockResolvedValue(copy("f2.png"));
    const files = createTaskFiles(read);
    const first = vi.fn(), second = vi.fn();
    files.preview("p1", "t1", source(1, "1".repeat(64)), first);
    files.preview("p1", "t1", source(2, "2".repeat(64)), second);
    await tick(); await tick();
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledExactlyOnceWith(copy("f2.png"));
  });
  it("shares the exact image read, detaching one viewer without withdrawing the other's preview", async () => {
    const read = vi.fn().mockResolvedValue(copy("f1.png"));
    const files = createTaskFiles(read);
    const first = vi.fn(), second = vi.fn();
    const remove = files.preview("p1", "t1", source(1), first);
    files.preview("p1", "t1", source(1), second);
    remove();
    await tick();
    expect(read).toHaveBeenCalledOnce();
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledExactlyOnceWith(copy("f1.png"));
  });
});

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
/** A card's file as its page names it: not read yet. */
const listed = (mime: string): Fetched => ({ path: "", name: "f1.png", mime, bytes: 3, thumbnail: false, source: source(1) });
function card(mime: string, removedDuringRead: boolean) {
  const pending = deferred<Fetched>(), read = vi.fn(() => pending.promise), opened: string[] = [], notices: string[] = [];
  const port: TaskFileCardPort = {
    files: createTaskFiles(read), previews: () => true, open: async (path) => { opened.push(path); return null; },
    notify: (tone, text) => { notices.push(`${tone} ${text}`); },
  };
  let dispose!: () => void;
  const shown = createRoot((done) => { dispose = done; return taskFileCard(listed(mime), "p1", "t1", port); });
  return {
    shown, read, opened, notices, dispose,
    finish: () => { if (removedDuringRead) dispose(); pending.resolve(copy("f1.png")); },
    fail: (error: Error) => pending.reject(error),
  };
}

describe("a task file card (zerus-cg5h.28)", () => {
  it("applies its preview only while it is still shown", async () => {
    for (const removed of [false, true]) {
      const c = card("image/png", removed);
      await tick();
      expect(c.read).toHaveBeenCalledOnce();
      c.finish();
      await tick();
      expect(c.shown.copy()).toEqual(removed ? undefined : copy("f1.png"));
      c.dispose();
    }
  });
  it("an open whose read ends after the card was removed neither keeps the copy nor opens the file", async () => {
    for (const removed of [false, true]) {
      const c = card("text/plain", removed);
      await tick();
      expect(c.read).not.toHaveBeenCalled();
      const opening = c.shown.open();
      void c.shown.open();
      await tick();
      expect(c.read).toHaveBeenCalledOnce();
      expect(c.shown.reading()).toBe(true);
      c.finish();
      await opening;
      expect(c.opened).toEqual(removed ? [] : ["cache/x/f1.png"]);
      expect(c.shown.copy()).toEqual(removed ? undefined : copy("f1.png"));
      expect([c.shown.reading(), c.notices]).toEqual([false, []]);
      c.dispose();
    }
  });
  it("an open whose read fails says why and is no longer reading", async () => {
    const c = card("text/plain", false);
    const opening = c.shown.open();
    await tick();
    expect(c.shown.reading()).toBe(true);
    c.fail(new Error("This attachment changed. Refresh this task."));
    await opening;
    expect([c.shown.reading(), c.shown.copy(), c.opened]).toEqual([false, undefined, []]);
    expect(c.notices).toEqual(["error Error: This attachment changed. Refresh this task."]);
    c.dispose();
  });
  it("a card removed while an earlier preview is pending never reads its own", async () => {
    const pending = deferred<Fetched>(), read = vi.fn(() => pending.promise);
    const port: TaskFileCardPort = { files: createTaskFiles(read), previews: () => true, open: async () => null, notify: () => {} };
    const image = (file: number): Fetched => ({ ...listed("image/png"), name: `f${file}.png`, source: source(file, String(file).repeat(64)) });
    let first!: () => void, second!: () => void;
    createRoot((done) => { first = done; taskFileCard(image(1), "p1", "t1", port); });
    createRoot((done) => { second = done; taskFileCard(image(2), "p1", "t1", port); });
    await tick();
    expect(read).toHaveBeenCalledExactlyOnceWith("p1", "t1", source(1, "1".repeat(64)));
    second();
    pending.resolve(copy("f1.png"));
    await tick();
    expect(read).toHaveBeenCalledOnce();
    first();
  });
  it("skips disabled previews, retires old viewers and keeps the read slot across rapid toggles", async () => {
    const [previews, enable] = createSignal(false);
    const old = deferred<Fetched>(), current = deferred<Fetched>();
    const read = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
    const port: TaskFileCardPort = { files: createTaskFiles(read), previews, open: vi.fn(), notify: vi.fn() };
    const view = createRoot(dispose => {
      const card = taskFileCard(listed("image/png"), "p", "t", port);
      return { dispose, card };
    });
    try {
      await tick();
      expect(read).not.toHaveBeenCalled();
      enable(true);
      await tick();
      for (let i = 0; i < 100; i++) { enable(false); enable(true); }
      expect(read).toHaveBeenCalledOnce();
      old.resolve(copy("old.png"));
      await tick();
      expect(view.card.copy()).toBeUndefined();
      expect(read).toHaveBeenCalledTimes(2);
      current.resolve(copy("current.png"));
      await tick();
      expect(view.card.copy()).toEqual(copy("current.png"));
      enable(false);
      expect(view.card.copy()).toBeUndefined();
      await tick();
      expect(read).toHaveBeenCalledTimes(2);
      expect(port.open).not.toHaveBeenCalled();
    } finally { view.dispose(); }
  });
  it("keeps a requested Open alive when previews are disabled mid-read", async () => {
    const [previews, enable] = createSignal(true);
    const pending = deferred<Fetched>(), read = vi.fn(() => pending.promise);
    const port: TaskFileCardPort = { files: createTaskFiles(read), previews, open: vi.fn(), notify: vi.fn() };
    const view = createRoot(dispose => ({ dispose, card: taskFileCard(listed("image/png"), "p", "t", port) }));
    try {
      await tick();
      const opening = view.card.open();
      enable(false);
      pending.resolve(copy("clicked.png"));
      await opening;
      expect(read).toHaveBeenCalledOnce();
      expect(port.open).toHaveBeenCalledExactlyOnceWith("cache/x/clicked.png");
      enable(true);
      await tick();
      expect(read).toHaveBeenCalledOnce();
    } finally { view.dispose(); }
  });
});
