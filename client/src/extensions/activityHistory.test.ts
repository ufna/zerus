// @vitest-environment happy-dom
import { batch, createMemo, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createActivity } from "../store/activity";
import { settingsReady } from "../store/settings";
import { buildTranscript } from "../ui/sessions/transcript";
import type { ActivityItem, ToolEvent } from "../ui/sessions/types";
import * as media from "../ui/sessions/media";
import { toolMediaProcessor } from "./activity";
import { createToolHistory } from "./activityHistory";
import { setExtensionEnabled } from "./registry";

const id = "activity.tool-media";
const frames = new Map<number, FrameRequestCallback>();
const disposers: (() => void)[] = [];
function tick() {
  const pending = [...frames.values()];
  frames.clear();
  pending.forEach(run => run(0));
}
beforeEach(async () => {
  await settingsReady;
  let next = 0;
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => { frames.set(++next, run); return next; });
  vi.stubGlobal("cancelAnimationFrame", (key: number) => frames.delete(key));
});
afterEach(async () => {
  disposers.splice(0).forEach(stop => stop());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  frames.clear();
  await setExtensionEnabled(id, true);
});

const output = (text: string, resultTool = "Bash"): ToolEvent =>
  ({ resultTool, detail: () => text, label: "private", size: text.length, process: "private", at: "" });
const host = (rows: ToolEvent[], excerpt = false) => createRoot(stop => {
  disposers.push(stop);
  const [scope, setScope] = createSignal<symbol | undefined>(Symbol());
  const [group, setGroup] = createSignal(rows);
  return { scope, setScope, setGroup, stop, result: createToolHistory(scope, group, () => excerpt) };
});

it("replays only projected finished output, once per page, within a single group budget", () => {
  const consume = vi.spyOn(toolMediaProcessor, "process");
  const process = vi.spyOn(media, "toolMedia");
  const blocked = vi.fn(() => "Saved /private.png");
  const hidden = { ...output(""), detail: blocked };
  const page = Array.from({ length: 8 }, () => output("Saved /a.png"));
  const view = host([
    { ...hidden, resultTool: undefined }, { ...hidden, resultTool: "web_fetch" },
    ...page, output("Saved /b.png" + " ".repeat(media.TOOL_MEDIA_SCAN)), hidden,
  ], true);
  expect(process).not.toHaveBeenCalled();
  tick();
  expect(view.result()).toBeUndefined();
  expect(process).toHaveBeenCalledExactlyOnceWith(page.map(() => ({ tool: "Bash", detail: "Saved /a.png" })));
  tick();
  expect(view.result()).toMatchObject({
    media: ["/a.png", "/b.png"],
    coverage: { scope: "tool-group", results: 9, gaps: ["excerpt", "text"] },
  });
  const identity = view.result()!.identity;
  expect(identity).toEqual({ source: view.scope(), row: expect.any(Symbol), revision: 1 });
  expect(consume.mock.calls.map(([page]) => page)).toEqual([
    { identity, offset: 0, results: process.mock.calls[0][0], more: true, gaps: ["excerpt"] },
    { identity, offset: 8, results: process.mock.calls[1][0], more: false, gaps: ["excerpt", "text"] },
  ]);
  const units = process.mock.calls.flatMap(([input]) => input).reduce((sum, item) =>
    sum + (typeof item === "string" ? item : item.detail).length, 0);
  expect(units).toBe(media.TOOL_MEDIA_SCAN);
  expect(blocked).not.toHaveBeenCalled();
  expect(frames.size).toBe(0);
});

it("fences a page that loses its scope during projection or processing", () => {
  const view = host([]);
  const next = vi.fn(() => "Saved /second.png");
  const process = vi.spyOn(toolMediaProcessor, "process");
  view.setGroup([
    { ...output(""), detail: () => { view.setScope(undefined); return "Saved /first.png"; } },
    { ...output(""), detail: next },
  ]);
  tick();
  expect(next).not.toHaveBeenCalled();
  expect(process).not.toHaveBeenCalled();
  view.setGroup([output("Saved /third.png")]);
  view.setScope(Symbol());
  process.mockImplementationOnce(() => { view.setScope(undefined); return ["/late.png"]; });
  tick();
  expect(process).toHaveBeenCalledOnce();
  expect(view.result()).toBeUndefined();
  expect(frames.size).toBe(0);
});

it("reports event and output limits and never reads the next page after reaching four images", () => {
  const consumed = vi.fn(() => "");
  const hidden = { ...output(""), detail: consumed };
  const view = host([...Array(24).fill(output("")), hidden]);
  tick(); tick(); tick();
  expect(view.result()?.coverage).toEqual({ scope: "tool-group", results: 24, gaps: ["events"] });
  view.setGroup([output("Saved /1.png /2.png /3.png /4.png /5.png"), ...Array(7).fill(output("")), hidden]);
  tick();
  expect(view.result()?.media).toEqual(["/1.png", "/2.png", "/3.png", "/4.png"]);
  expect(view.result()?.coverage.gaps).toEqual(["output"]);
  expect(consumed).not.toHaveBeenCalled();
  expect(frames.size).toBe(0);
  view.stop();
  expect(view.result()).toBeUndefined();
});

it("revokes queued reads and in-progress pages, then starts a new revision on reactivation", async () => {
  const read = vi.fn(() => "Saved /previous.png");
  const view = host([{ ...output(""), detail: read }]);
  await setExtensionEnabled(id, false);
  expect(frames.size).toBe(0);
  tick();
  expect(read).not.toHaveBeenCalled();
  await setExtensionEnabled(id, true);
  tick();
  const previous = view.result()!.identity;
  view.setGroup([...Array(8).fill(output("Saved /partial.png")), { ...output(""), detail: read }]);
  expect(view.result()).toBeUndefined();
  tick();
  await setExtensionEnabled(id, false);
  tick();
  expect(read).toHaveBeenCalledOnce();
  expect(view.result()).toBeUndefined();
  view.setGroup([output("Saved /new.png")]);
  await setExtensionEnabled(id, true);
  tick();
  expect(view.result()?.media).toEqual(["/new.png"]);
  expect(view.result()?.identity.row).toBe(previous.row);
  expect(view.result()?.identity.revision).toBeGreaterThan(previous.revision);
  view.setGroup([{ ...output(""), detail: read }]);
  view.stop();
  expect(frames.size).toBe(0);
  tick();
  expect(read).toHaveBeenCalledOnce();
});

it("discards a failed page, redacts the failure and admits a revised group", () => {
  const log = vi.spyOn(console, "warn").mockImplementation(() => {});
  const process = vi.spyOn(media, "toolMedia");
  const view = host(Array(9).fill(output("Saved /private.png")));
  tick();
  process.mockImplementationOnce(() => { throw new Error("private output"); });
  tick();
  expect(view.result()?.media).toEqual([]);
  expect(view.result()?.coverage.gaps).toEqual(["failure"]);
  expect(log).toHaveBeenCalledExactlyOnceWith("Activity history processor failed", id);
  view.setGroup([output("Saved /next.png")]);
  tick();
  expect(view.result()?.media).toEqual(["/next.png"]);
});

it("replays a follow trace with revised, reordered and replaced history without extra reads", () => {
  const follow = vi.fn(async () => {});
  const store = createActivity({ follow, unfollow: async () => {} });
  const target = { computer: "peer", key: "run:a", id: "peer\nrun:a", name: "claude/project/a" };
  store.follow(target);
  const result = createRoot(stop => {
    disposers.push(stop, () => store.follow(undefined));
    const owner = createMemo(() => store.target() ? Symbol() : undefined);
    const group = createMemo(() => (buildTranscript(store.events())[0] as ActivityItem | undefined)?.events);
    return createToolHistory(owner, group, () => false);
  });
  const apply = (kind: string, payload: unknown) => store.applyActivity([{ ...target, kind, payload }]);
  const event = (seq: number, name: string) => ({
    seq, id: String(seq), type: "PostToolUse", tool: "Write", detail: "Saved /" + name + ".png",
  });
  apply("events", { events: [event(2, "initial")] });
  tick();
  expect(result()?.media).toEqual(["/initial.png"]);
  apply("event", { id: "2", rev: 3, event: event(2, "revised") });
  apply("event", { id: "2", rev: 2, event: event(2, "obsolete") });
  apply("events", { events: [event(1, "older")] });
  tick();
  expect(result()?.media).toEqual(["/older.png", "/revised.png"]);
  apply("replace", { events: [event(2, "short")] });
  expect(result()).toBeUndefined();
  tick();
  expect(result()?.media).toEqual(["/short.png"]);
  apply("replace", { events: [] });
  expect(result()).toBeUndefined();
  expect(follow).toHaveBeenCalledOnce();
});

it("bounds work across 256 mounted consumers and 10,000 source changes", () => {
  const read = vi.fn(() => "Saved /stale.png");
  const peers = Array.from({ length: 256 }, () => host([{ ...output(""), detail: read }]));
  expect(frames.size).toBe(1);
  expect(peers.filter(p => p.result()?.coverage.gaps.includes("overload"))).toHaveLength(192);
  tick();
  expect(read.mock.calls.length).toBeLessThanOrEqual(4);
  peers.forEach(p => p.stop());
  expect(frames.size).toBe(0);
  read.mockClear();
  const view = host([output("")]);
  for (let i = 0; i < 10_000; i++) {
    batch(() => {
      view.setScope(Symbol());
      view.setGroup([{ ...output(""), detail: read }]);
    });
  }
  expect(frames.size).toBe(1);
  view.setGroup([output("Saved /current.png")]);
  tick();
  expect(read).not.toHaveBeenCalled();
  expect(view.result()?.identity.source).toBe(view.scope());
  expect(view.result()?.media).toEqual(["/current.png"]);
  view.setScope(undefined);
  expect(view.result()).toBeUndefined();
});
