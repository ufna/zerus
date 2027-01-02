// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, onTestFinished, vi } from "vitest";
import { batch, createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { emptyBatch, type ActivityEvent, type CardView, type ComposerView, type QuestionView } from "../../types";
import { rowOut } from "../../store/testing";
import questionCards from "../../../fixtures/question-card-v1.json";
import * as ui from "../../store/ui";
import { setLinkedPosition } from "../../store/linkedPosition";
import { composer } from "../../store/composer";
import type { ActivitySource } from "../../store/activitySource";
import { createActivity } from "../../store/activity";
import { restoreSettings, setSetting } from "../../store/settings";
import * as bridge from "../../bridge";
import * as catalog from "../../store/catalog";
import * as mediaStore from "../../store/media";
import { setExtensionEnabled } from "../../extensions/registry";
import * as media from "./media";
import type { Session } from "./types";

// Exercise Activity's navigation and placement with deterministic row geometry.
// The virtualizer's own measurement/anchor behavior has separate coverage.
vi.mock("@tanstack/solid-virtual", async original => ({
  ...await original<object>(),
  createVirtualizer: (options: { count: number; getItemKey(index: number): string }) => ({
    itemSizeCache: new Map(), scrollOffset: 0,
    measure() {}, measureElement() {}, resizeItem() {},
    getTotalSize: () => options.count * 110,
    get measurementsCache() { return Array.from({ length: options.count }, (_, index) => ({ start: index * 110 })); },
    getVirtualItems: () => Array.from({ length: options.count }, (_, index) => ({ key: options.getItemKey(index), index, start: index * 110, end: index * 110 + 100 })),
  }),
}));

import { OwnMessageNavigation } from "./OwnMessageNavigation";
import { ActivityView, activityShowsReply, following, jumpToLatest, unseen } from "./Activity";
import { loadMarkdown } from "./markdown";

const questionHeight = 800;
let dispose: (() => void) | undefined;
let frames: Map<number, FrameRequestCallback>, serial = 0;
const settle = async () => {
  for (let n = 0; n < 12; n++) {
    await Promise.resolve();
    const pending = [...frames.values()]; frames.clear();
    pending.forEach(run => run(n * 16));
  }
};
beforeEach(async () => {
  frames = new Map(); vi.useFakeTimers();
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => { frames.set(++serial, run); return serial; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(900);
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function(this: HTMLElement) {
    return this.querySelectorAll(".act-virtual-row").length * 110 + 40 + (this.querySelector(".qcard") ? questionHeight : 0);
  });
  vi.spyOn(HTMLElement.prototype, "scrollTo").mockImplementation(function(this: HTMLElement, options?: ScrollToOptions | number) {
    const top = typeof options === "object" ? options.top ?? 0 : options ?? 0;
    this.scrollTop = Math.max(0, Math.min(top, this.scrollHeight - this.clientHeight));
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function(this: HTMLElement) {
    const scroller = this.closest<HTMLElement>(".act-scroll");
    const row = this.closest<HTMLElement>(".act-virtual-row");
    const question = this.classList.contains("qcard");
    const start = question && scroller ? scroller.scrollHeight - questionHeight - 40 : row ? Number(row.dataset.index) * 110 : 0;
    const height = question ? questionHeight : this.classList.contains("act-virtual") ? this.scrollHeight - 40 : this.classList.contains("act-scroll") ? this.clientHeight : 100;
    const top = this.classList.contains("act-scroll") ? 0 : start + 40 - (scroller?.scrollTop ?? 0);
    return { top, bottom: top + height, left: 0, right: 900, width: 900, height, x: 0, y: top, toJSON() {} };
  });
  await loadMarkdown();
});
afterEach(() => {
  dispose?.(); dispose = undefined; document.body.replaceChildren(); composer.apply(undefined);
  vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals();
});

const events = (from: number, count = 20): ActivityEvent[] => Array.from({ length: count }, (_, i) => ({ seq: from + i, type: "AgentMessage", source: "codex_transcript", detail: `Reply ${from + i}`, at: 1_793_000_000 + from + i }));
function mount(readOnly = false, attachmentScope?: ActivitySource["attachmentScope"]) {
  const [target, setTarget] = createSignal("first-" + serial);
  const [rows, setRows] = createSignal(events(1));
  const [loaded, setLoaded] = createSignal(true);
  const [summary, setSummary] = createSignal<Record<string, unknown>>();
  const [loadingOlder, setLoadingOlder] = createSignal(false);
  const [olderDone, setOlderDone] = createSignal(false);
  const [error, setError] = createSignal<string>();
  const loadOlder = vi.fn();
  const source: ActivitySource = {
    target: () => ({ id: target() }), events: rows, loaded, loadOlder, readOnly, attachmentScope,
    summary, loadingOlder, olderDone, ended: () => false, error,
  };
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => [createComponent(ActivityView, { source }), createComponent(OwnMessageNavigation, {})], host);
  return { scroller: host.querySelector<HTMLElement>(".act-scroll")!, source, target, setTarget, setRows, setLoaded, setSummary, setLoadingOlder, setOlderDone, setError, loadOlder, host };
}
async function read(scroller: HTMLElement, top: number) {
  scroller.dispatchEvent(new WheelEvent("wheel", { deltaY: -1, bubbles: true }));
  scroller.scrollTop = top; scroller.dispatchEvent(new Event("scroll"));
  await vi.advanceTimersByTimeAsync(250); await settle();
}

async function ask() {
  const view = structuredClone(questionCards[0]) as CardView;
  view.forms[0].other!.checked = true;
  Object.assign(view.forms[0].text!, { visible: true, enabled: true });
  const question: QuestionView = { card: "question-1", revision: 1, epoch: 1, view, asked: "", asked_tip: "",
    terminal_label: { source: "Open Terminal" }, native_ui: false };
  composer.apply({ handle: 1, key: "test", loaded: true, question } as ComposerView);
  await vi.dynamicImportSettled();
  await settle();
}

it("keeps one live question below new rows without interrupting reading or losing an answer", async () => {
  const { scroller, setRows, host, target } = mount();
  await settle();
  await read(scroller, 595);
  await ask();
  const field = scroller.querySelector<HTMLInputElement>(".act-col > .qcard .qcard-text")!;
  expect(host.querySelectorAll(".qcard")).toHaveLength(1);
  expect(scroller.scrollTop).toBe(595);
  expect(following()).toBe(false);
  jumpToLatest(); await settle();
  expect(scroller.scrollTop).toBe(scroller.scrollHeight - 400);
  expect(activityShowsReply(target(), "20:answer")).toBe(false);
  await read(scroller, scroller.scrollHeight - questionHeight - 300);
  expect(activityShowsReply(target(), "20:answer")).toBe(true);
  field.value = "My draft";
  // While the question alone fills the viewport, anchor the form itself.
  await read(scroller, scroller.scrollHeight - 550);
  const card = field.closest(".qcard")!, top = card.getBoundingClientRect().top;
  setRows(events(1, 21)); await settle();
  expect(card.getBoundingClientRect().top).toBe(top);
  expect(card.previousElementSibling?.textContent).toContain("Reply 21");
  await read(scroller, 595);
  setRows(events(1, 22)); await settle();
  expect(scroller.scrollTop).toBe(595);
  jumpToLatest(); await settle();
  expect(scroller.querySelector(".qcard-text")).toBe(field);
  expect(field.value).toBe("My draft");
  expect(scroller.scrollTop).toBe(scroller.scrollHeight - 400);
  composer.apply(undefined); await settle();
  expect(host.querySelector(".qcard")).toBeNull();
});

it("shows a pending question during a stalled first page and keeps its input when the page arrives", async () => {
  const view = mount();
  await settle();
  const first = view.target();
  await read(view.scroller, 595);
  view.setTarget("other-" + serial); await settle();
  view.source.stalled = () => true;
  batch(() => { view.setTarget(first); view.setRows([]); view.setLoaded(false); });
  await ask();
  const field = view.scroller.querySelector(".qcard-text");
  expect(field).toBeTruthy();
  expect(view.scroller.getAttribute("aria-busy")).toBe("false");
  expect(view.scroller.textContent).toContain("Activity did not load");
  expect(following()).toBe(true);
  batch(() => { view.setRows(events(1)); view.setLoaded(true); }); await settle();
  expect(view.scroller.querySelector(".qcard-text")).toBe(field);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

it("never puts the live question in a read-only history", async () => {
  const view = mount(true);
  await ask();
  expect(view.host.querySelector(".qcard")).toBeNull();
});

const tools = (start: number): ActivityEvent[] => Array.from({ length: 100 }, (_, i) =>
  ({ seq: start + i, type: "PostToolUse", tool: "Bash", detail: "Hidden output" }));

it("fills a sparse concise view with older conversation without revealing routine tools", async () => {
  const view = mount();
  view.setRows(tools(500));
  view.setSummary({ message_events: [own(20), own(30), own(40)] });
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true));
  await settle();
  expect(view.scroller.querySelectorAll(".act-msg.k-user")).toHaveLength(3);
  expect(view.loadOlder).toHaveBeenCalledExactlyOnceWith();
  batch(() => { view.setRows([...tools(400), ...tools(500)]); view.setLoadingOlder(false); });
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(2);
  batch(() => { view.setRows([...events(300, 6), ...tools(400), ...tools(500)]); view.setLoadingOlder(false); });
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(2);
  expect(view.scroller.textContent).toContain("Reply 305");
  expect(view.scroller.textContent).not.toContain("Hidden output");
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

it("bounds automatic history reads even when every earlier page is hidden", async () => {
  const view = mount();
  view.setRows(tools(1000));
  view.setSummary({});
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true));
  await settle();
  for (let seq = 900; seq >= 500; seq -= 100) {
    batch(() => { view.setRows([...tools(seq), ...view.source.events()]); view.setLoadingOlder(false); });
    await settle();
  }
  expect(view.loadOlder).toHaveBeenCalledTimes(3);
  view.host.querySelector<HTMLButtonElement>(".act-read-older")!.click();
  expect(view.loadOlder).toHaveBeenCalledTimes(4);
});

it("waits for the initial summary and stops on a page that did not move back", async () => {
  const view = mount();
  view.setRows(tools(500));
  await settle();
  expect(view.loadOlder).not.toHaveBeenCalled();
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true));
  view.setSummary({});
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(1);
  batch(() => { view.setRows([...tools(500), ...tools(600)]); view.setLoadingOlder(false); });
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(1);
});

it("follows the oldest journal row when live replies and earlier pages arrive out of order", async () => {
  const view = mount();
  const live = { type: "AgentMessage", source: "codex_transcript", detail: "Working" };
  view.setRows([live, ...tools(500)]);
  view.setSummary({});
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true));
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(1);
  batch(() => { view.setRows([...view.source.events(), ...tools(400)]); view.setLoadingOlder(false); });
  await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(2);
});

it("uses the separate reply window before deciding whether older rows are needed", async () => {
  const view = mount();
  view.setRows(tools(500));
  view.setSummary({ provider_messages: events(300, 10) });
  await settle();
  expect(view.scroller.textContent).toContain("Reply 309");
  expect(view.loadOlder).not.toHaveBeenCalled();
});

it("does not automatically page past the live window into inherited history", async () => {
  const view = mount();
  view.source.hasEarlierNative = () => true;
  view.setRows(tools(500));
  view.setSummary({});
  await settle();
  expect(view.loadOlder).not.toHaveBeenCalled();
});

it("restores each session's reading row after switching, including new events while away", async () => {
  const view = mount(); await settle();
  const first = view.target();
  expect(view.scroller.querySelector<HTMLElement>(".act-col")?.style.visibility).toBe("visible");
  expect(view.scroller.querySelectorAll(".act-virtual-row")).toHaveLength(20);
  expect(following()).toBe(true);
  await read(view.scroller, 595);
  expect(following()).toBe(false);
  batch(() => { view.setTarget("second-" + serial); view.setRows(events(100)); }); await settle();
  expect(following()).toBe(true);
  await read(view.scroller, 815);
  const second = view.target();
  batch(() => { view.setTarget(first); view.setRows(events(1, 25)); }); await settle();
  expect(view.scroller.scrollTop).toBe(595);
  expect(following()).toBe(false);
  view.setRows(events(1, 26)); await settle();
  expect(view.scroller.scrollTop).toBe(595);
  batch(() => { view.setTarget(second); view.setRows(events(100)); }); await settle();
  expect(view.scroller.scrollTop).toBe(815);
  jumpToLatest(); await settle();
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
  batch(() => { view.setTarget(first); view.setRows(events(1)); }); await settle();
  batch(() => { view.setTarget(second); view.setRows(events(100, 30)); }); await settle();
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

it("keeps the reading position when showing or hiding Activity details", async ({ onTestFinished }) => {
  onTestFinished(restoreSettings);
  const view = mount();
  const rows = [{ seq: 1, type: "AgentThinking", detail: "Reasoning" }, ...events(2)];
  view.setRows(rows); await settle();
  await read(view.scroller, 595);
  const anchor = view.scroller.querySelector("#item-s8")!;
  const top = anchor.getBoundingClientRect().top;
  expect(following()).toBe(false);
  view.setRows([...rows, { seq: 22, type: "PreToolUse", tool: "Bash" }]); await settle();
  expect(unseen()).toBe(0);
  await setSetting("workspace/activityDetailedOutput", true, { persist: false }); await settle();
  expect(view.scroller.querySelector(".act-thinking")).not.toBeNull();
  expect(anchor.getBoundingClientRect().top).toBe(top);
  expect(unseen()).toBe(1);
  await setSetting("workspace/activityDetailedOutput", false, { persist: false }); await settle();
  expect(view.scroller.querySelector(".act-thinking")).toBeNull();
  expect(anchor.getBoundingClientRect().top).toBe(top);
  expect(unseen()).toBe(0);
});

it("restores after the Activity tab remounts and anchors by message rather than absolute pixels", async () => {
  const view = mount(); await settle();
  await read(view.scroller, 595);
  dispose!(); dispose = undefined;
  view.setRows(events(1, 25));
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(ActivityView, { source: view.source }), host);
  await settle();
  const scroller = host.querySelector<HTMLElement>(".act-scroll")!;
  expect(scroller.scrollTop).toBe(595);
  expect(following()).toBe(false);
  const first = view.target();
  batch(() => { view.setTarget("away-" + serial); view.setRows(events(100)); }); await settle();
  batch(() => { view.setTarget(first); view.setRows([...events(90, 3), ...events(1, 25)]); }); await settle();
  expect(scroller.scrollTop).toBe(595 + 3 * 110);
});

it("waits for a delayed first page and requests the saved window once if it left the tail", async () => {
  const view = mount(); await settle();
  const first = view.target();
  await read(view.scroller, 595);
  batch(() => { view.setTarget("other-" + serial); view.setRows(events(100)); }); await settle();
  batch(() => { view.setTarget(first); view.setLoaded(false); view.setRows([]); }); await settle();
  expect(view.loadOlder).not.toHaveBeenCalled();
  batch(() => { view.setRows(events(1000)); view.setLoaded(true); }); await settle();
  expect(view.loadOlder).toHaveBeenCalledExactlyOnceWith(5);
  view.setRows([...events(1), ...events(1000)]); await settle();
  expect(view.scroller.scrollTop).toBe(595);
  expect(following()).toBe(false);
});

it("keeps loading text out of a quick switch and shows it when a first page is delayed", async () => {
  const view = mount(); await settle();
  const opening = () => view.host.querySelector('.activity .act-col[role="status"]');
  batch(() => { view.setTarget("slow-" + serial); view.setRows([]); view.setLoaded(false); });
  await settle();
  expect(opening()).toBeNull();
  await vi.advanceTimersByTimeAsync(150);
  expect(opening()?.textContent).toContain("Reading activity");
  batch(() => { view.setRows(events(100)); view.setLoaded(true); });
  await settle();
  expect(opening()).toBeNull();
  expect(view.scroller.querySelector<HTMLElement>(".act-col")?.style.visibility).toBe("visible");
});

function liveHistory() {
  const source = createActivity({ follow: async () => {}, unfollow: async () => {} });
  const open = (key: string) => source.follow({ id: key, key, computer: "", name: "codex/example/" + key });
  const publish = (kind: string, payload: unknown, key = source.target()!.key) =>
    source.applyActivity([{ computer: "", key, kind, payload }]);
  const summary = (key?: string) => publish("state", { rev: 1, value: { provider_messages: events(20, 12) } }, key);
  const journal = () => publish("events", { events: events(1, 2) });
  const host = document.createElement("div"); document.body.append(host);
  const moves = vi.spyOn(Element.prototype, "animate").mockImplementation(() => ({ cancel() {} }) as Animation);
  const unmount = render(() => createComponent(ActivityView, { source }), host);
  dispose = () => { unmount(); source.follow(undefined); };
  const scroller = host.querySelector<HTMLElement>(".act-scroll")!;
  const busy = () => scroller.getAttribute("aria-busy") === "true";
  return { open, publish, summary, journal, scroller, busy, moves };
}

it("places a split live history once and animates only subsequent replies", async () => {
  const { open, publish, summary, journal, scroller, busy, moves } = liveHistory();
  for (const key of ["a", "b", "a"]) {
    open(key); journal(); await settle();
    await vi.advanceTimersByTimeAsync(450); await settle();
    expect(busy()).toBe(true);
    summary(); await settle();
    expect(busy()).toBe(false);
    expect(scroller.textContent).toContain("Reply 31");
    expect(scroller.scrollTop).toBe(scroller.scrollHeight - 400);
    expect(moves).not.toHaveBeenCalled();
  }
  publish("events", { events: events(32, 1) }); await settle();
  expect(scroller.textContent).toContain("Reply 32");
  expect(moves).toHaveBeenCalled();
});

it("bounds the wait per visit and absorbs a late first summary without dimming the journal", async () => {
  const { open, summary, journal, scroller, busy, moves } = liveHistory();
  open("a"); journal(); await settle();
  await vi.advanceTimersByTimeAsync(450);
  open("b"); journal(); summary("a"); await settle();
  await vi.advanceTimersByTimeAsync(450); await settle();
  expect(busy()).toBe(true);
  await vi.advanceTimersByTimeAsync(600); await settle();
  expect(busy()).toBe(false);
  expect(scroller.textContent).toContain("Reply 2");
  expect(scroller.textContent).not.toContain("Reply 31");
  summary(); await settle();
  expect(busy()).toBe(false);
  expect(scroller.textContent).toContain("Reply 31");
  expect(scroller.scrollTop).toBe(scroller.scrollHeight - 400);
  expect(moves).not.toHaveBeenCalled();
});

it("restores a provider row after the journal instead of falling back to a different message", async () => {
  const { open, summary, journal, scroller, busy } = liveHistory();
  open("reading"); summary(); journal(); await settle();
  await read(scroller, 595);
  open("other"); journal(); summary(); await settle();
  open("reading"); journal(); await settle();
  expect(busy()).toBe(true);
  summary(); await settle();
  expect(following()).toBe(false);
  expect(scroller.scrollTop).toBe(595);
});

it("keeps the question usable during a split read and the journal visible through a reconnect", async () => {
  const { open, publish, summary, journal, scroller, busy } = liveHistory();
  open("question"); journal(); await ask();
  const field = scroller.querySelector(".qcard-text");
  expect(field).toBeTruthy();
  expect(busy()).toBe(false);
  summary(); await settle();
  expect(scroller.querySelector(".qcard-text")).toBe(field);
  expect(scroller.textContent).toContain("Reply 31");
  composer.apply(undefined);
  open("offline"); journal(); publish("connection", { ready: false }); await settle();
  expect(busy()).toBe(false);
  const first = scroller.querySelector("#item-s1");
  expect(first).toBeTruthy();
  publish("connection", { ready: true }); await settle();
  expect(scroller.querySelector("#item-s1")).toBe(first);
  summary(); await settle();
  expect(scroller.textContent).toContain("Reply 31");
});

it("keeps submitted receipts behind the opening state until the recorded page is placed", async () => {
  const view = mount(); await settle();
  const column = () => view.scroller.querySelector<HTMLElement>(".act-col")!;
  const request = "00000001-2222-4444-8888-000000000001";
  batch(() => { view.setTarget("receipts-" + serial); view.setRows([]); view.setLoaded(false); });
  view.setSummary({ run_id: "r", conversation_id: "c", codex_queued_messages: [{
    type: "CodexQueueReceipt", status: "submitted", source: "hgs_delivery", transport: "codex_queue",
    request_id: request, message_id: request, native_queued_message_id: "00000002-2222-4444-8888-000000000002",
    run_id: "r", conversation_id: "c",
    at: 1_793_000_002, detail: "Submitted before the page arrived", attachments: [],
  }] });
  await vi.advanceTimersByTimeAsync(300); await settle();
  expect(column().style.visibility).toBe("hidden");
  expect(view.scroller.getAttribute("aria-busy")).toBe("true");
  expect(view.host.querySelector('.activity .act-col[role="status"]')?.textContent).toContain("Reading activity");

  batch(() => { view.setRows(events(1)); view.setLoaded(true); }); await settle();
  expect(column().style.visibility).toBe("visible");
  expect(column().textContent).toContain("Submitted before the page arrived");
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

it("an explicit Latest request cancels restoration while the first page is pending", async () => {
  const view = mount(); await settle();
  const first = view.target();
  await read(view.scroller, 595);
  batch(() => { view.setTarget("away-" + serial); view.setRows(events(100)); }); await settle();
  batch(() => { view.setTarget(first); view.setLoaded(false); view.setRows([]); }); await settle();
  jumpToLatest();
  batch(() => { view.setLoaded(true); view.setRows(events(1, 30)); }); await settle();
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
  expect(view.loadOlder).not.toHaveBeenCalled();
});

it("reads an expired saved window once, then returns to Latest when no earlier message is left", async () => {
  const view = mount(); await settle();
  const first = view.target();
  await read(view.scroller, 595);
  batch(() => { view.setTarget("away-" + serial); view.setRows(events(100)); }); await settle();
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true));
  batch(() => { view.setTarget(first); view.setRows(events(1000)); }); await settle();
  expect(view.loadOlder).toHaveBeenCalledExactlyOnceWith(5);
  // The journal before the new tail expired: each settled read returns no rows.
  for (let n = 0; n < 3; n++) { view.setLoadingOlder(false); await vi.advanceTimersByTimeAsync(10_000); await settle(); }
  expect(view.loadOlder).toHaveBeenCalledTimes(1);
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

it("places the nearest earlier surviving message at the top when no saved row returns, never the old pixel offset", async () => {
  const view = mount(); await settle();
  const first = view.target();
  await read(view.scroller, 595);
  batch(() => { view.setTarget("away-" + serial); view.setRows(events(100)); }); await settle();
  // The saved rows s6 to s9 were pruned; s4 is the nearest earlier message.
  batch(() => { view.setTarget(first); view.setRows([...events(1, 4), ...events(15, 10)]); }); await settle();
  expect(view.loadOlder).not.toHaveBeenCalled();
  expect(view.scroller.querySelector("#item-s4")!.getBoundingClientRect().top).toBe(0);
  expect(view.scroller.scrollTop).toBe(3 * 110 + 40);
  expect(following()).toBe(false);
  view.setRows([...events(1, 4), ...events(15, 11)]); await settle();
  expect(view.scroller.scrollTop).toBe(3 * 110 + 40);
  expect(following()).toBe(false);
});

it("returns to Latest and follows when the saved session's transcript was cleared", async () => {
  const view = mount(); await settle();
  const first = view.target();
  await read(view.scroller, 595);
  batch(() => { view.setTarget("away-" + serial); view.setRows(events(100)); }); await settle();
  batch(() => { view.setTarget(first); view.setRows([]); }); await settle();
  expect(view.loadOlder).not.toHaveBeenCalled();
  expect(following()).toBe(true);
  view.setRows(events(30, 10)); await settle();
  expect(following()).toBe(true);
  expect(view.scroller.scrollTop).toBe(view.scroller.scrollHeight - 400);
});

const own = (seq: number, more: Partial<ActivityEvent> = {}): ActivityEvent => ({ seq, type: "UserPromptSubmit", source: "desktop", detail: `My message ${seq}`, ...more });
const nav = (host: HTMLElement, direction: "Previous" | "Next") => host.querySelector<HTMLButtonElement>(`button[aria-label="${direction} message from you"]`)!;
const highlighted = (host: HTMLElement) => host.querySelector(".act-own-highlight [id^='item-']")?.id;

it("navigates only this session's person rows in both directions and highlights briefly", async () => {
  const view = mount();
  view.setOlderDone(true);
  view.setRows([own(1), ...events(2, 2), own(4, { origin: "peer_message", sender: "codex/example/peer" }),
    own(5, { inherited_from: "another session" }), own(6, { agent_id: "child" }),
    { seq: 7, type: "PreToolUse", detail: "Tool" }, own(8, { source: "phone" }), ...events(9, 10)]);
  await settle();
  const previous = nav(view.host, "Previous"), next = nav(view.host, "Next");
  expect(previous).not.toBeNull(); expect(next.disabled).toBe(true);
  previous.click(); await settle();
  expect(highlighted(view.host)).toBe("item-s8");
  expect(view.host.querySelector("#item-s8")!.getBoundingClientRect().top).toBe(0);
  expect(following()).toBe(false); expect(next.disabled).toBe(true);
  previous.click(); await settle();
  expect(highlighted(view.host)).toBe("item-s1"); expect(previous.disabled).toBe(true); expect(next.disabled).toBe(false);
  next.click(); await settle(); expect(highlighted(view.host)).toBe("item-s8");
  await vi.advanceTimersByTimeAsync(2000); expect(highlighted(view.host)).toBeUndefined();
  jumpToLatest(); await settle(); expect(next.disabled).toBe(true); expect(previous.disabled).toBe(false);
});

it("reads one bounded older page at a time and stops as soon as an own message is found", async () => {
  const view = mount(); view.setRows(events(40));
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true)); await settle();
  const previous = nav(view.host, "Previous"); previous.click(); await settle();
  expect(view.loadOlder).toHaveBeenCalledExactlyOnceWith();
  expect(previous.disabled).toBe(true); expect(previous.getAttribute("aria-busy")).toBe("true");
  expect(previous.title).toContain("Reading earlier messages"); expect([...view.host.querySelectorAll("[role=status]")].map(status => status.textContent)).toContain("Reading earlier messages…");
  batch(() => { view.setRows([...events(20), ...events(40)]); view.setLoadingOlder(false); }); await settle();
  expect(view.loadOlder).toHaveBeenCalledTimes(2);
  batch(() => { view.setRows([own(19), ...events(20), ...events(40)]); view.setLoadingOlder(false); }); await settle();
  expect(highlighted(view.host)).toBe("item-s19"); expect(view.loadOlder).toHaveBeenCalledTimes(2);
  expect(previous.getAttribute("aria-busy")).toBe("false");
});

it("disables exhausted directions and cancels an older search on session change, error or Latest", async () => {
  const view = mount(); view.setRows(events(40));
  view.loadOlder.mockImplementation(() => view.setLoadingOlder(true)); await settle();
  nav(view.host, "Previous").click(); await settle();
  batch(() => { view.setOlderDone(true); view.setLoadingOlder(false); }); await settle();
  expect(nav(view.host, "Previous").disabled).toBe(true); expect(nav(view.host, "Next").disabled).toBe(true);
  view.setOlderDone(false); nav(view.host, "Previous").click(); await settle();
  batch(() => { view.setTarget("replacement-" + serial); view.setRows([own(1), ...events(2)]); view.setLoadingOlder(false); }); await settle();
  expect(highlighted(view.host)).toBeUndefined(); expect(view.loadOlder).toHaveBeenCalledTimes(2);
  view.setRows(events(40)); nav(view.host, "Previous").click(); await settle();
  batch(() => { view.setError("Unavailable"); view.setLoadingOlder(false); }); await settle();
  expect(nav(view.host, "Previous").getAttribute("aria-busy")).toBe("false"); expect(view.loadOlder).toHaveBeenCalledTimes(3);
  view.setError(undefined); nav(view.host, "Previous").click(); await settle(); jumpToLatest();
  batch(() => { view.setRows([own(1), ...events(40)]); view.setLoadingOlder(false); }); await settle();
  expect(highlighted(view.host)).toBeUndefined(); expect(following()).toBe(true);
});

it("includes the person's phone recording and rebases navigation after manual reading", async () => {
  const view = mount(); view.setOlderDone(true);
  view.setRows([own(1), ...events(2, 4), own(6, { source: "hgs_voice", voice: { state: "submitted", duration_ms: 1200 } }), ...events(7, 15)]);
  await settle();
  nav(view.host, "Previous").click(); await settle(); expect(highlighted(view.host)).toBe("item-s6");
  await read(view.scroller, 4 * 110 + 40);
  nav(view.host, "Previous").click(); await settle(); expect(highlighted(view.host)).toBe("item-s1");
});

it("runs the registered shortcut from the composer without editing or moving its focus", async () => {
  const { installShortcutRouter, platform, route } = await import("../../store/shortcuts");
  const view = mount(); view.setOlderDone(true); view.setRows([own(1), ...events(2)]); await settle();
  const field = document.createElement("textarea"); field.dataset.shortcutContext = "composer"; field.value = "Unsent draft"; view.host.append(field); field.focus();
  const stop = installShortcutRouter();
  try {
    const key = new KeyboardEvent("keydown", { key: "ArrowUp", code: "ArrowUp", ctrlKey: platform !== "macos", metaKey: platform === "macos", altKey: true, shiftKey: true, bubbles: true, cancelable: true });
    // happy-dom aliases AltGraph to Alt; this is a physical Ctrl+Alt chord.
    Object.defineProperty(key, "getModifierState", { value: () => false });
    expect(route(key)).toEqual({ run: "activity.previousOwn", consume: true });
    field.dispatchEvent(key); await settle();
    expect(key.defaultPrevented).toBe(true); expect(highlighted(view.host)).toBe("item-s1");
    expect(field.value).toBe("Unsent draft"); expect(document.activeElement).toBe(field);
  } finally { stop(); }
});

it("cancels an unpainted jump when a resumed run retains the same display window", async () => {
  const view = mount(); view.setOlderDone(true); view.setRows([own(1), ...events(2)]);
  const display = "retained-display-" + serial;
  view.source.displayKey = () => display;
  view.setTarget("before-resume-" + serial); await settle();
  const top = view.scroller.scrollTop;
  nav(view.host, "Previous").click();
  view.setTarget("after-resume-" + serial); await settle();
  expect(highlighted(view.host)).toBeUndefined(); expect(view.scroller.scrollTop).toBe(top);
});

it("keeps both direction states through a scroll burst and recomputes only after idle", async () => {
  const view = mount(); view.setOlderDone(true);
  view.setRows([own(1), ...events(2, 6), own(8), ...events(9, 20)]); await settle();
  const previous = nav(view.host, "Previous"), next = nav(view.host, "Next");
  const disabled = () => [previous.disabled, next.disabled];
  expect(disabled()).toEqual([false, true]);
  const flips: MutationRecord[] = [];
  const observer = new MutationObserver(records => flips.push(...records));
  observer.observe(previous, { attributes: true, attributeFilter: ["disabled"] });
  observer.observe(next, { attributes: true, attributeFilter: ["disabled"] });
  try {
    for (const top of [700, 300, 0]) {
      view.scroller.dispatchEvent(new WheelEvent("wheel", { deltaY: -1, bubbles: true }));
      view.scroller.scrollTop = top; view.scroller.dispatchEvent(new Event("scroll"));
      await vi.advanceTimersByTimeAsync(50); await settle();
      expect(disabled()).toEqual([false, true]); expect(flips).toHaveLength(0);
    }
    await vi.advanceTimersByTimeAsync(199); await settle();
    expect(disabled()).toEqual([false, true]); expect(flips).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1); await settle();
    expect(disabled()).toEqual([true, false]);
  } finally { observer.disconnect(); }
});

it("honors an enabled navigation click once the existing scroll gesture settles", async () => {
  const view = mount(); view.setOlderDone(true);
  view.setRows([own(1), ...events(2, 6), own(8), ...events(9, 20)]); await settle();
  view.scroller.dispatchEvent(new WheelEvent("wheel", { deltaY: -1, bubbles: true }));
  view.scroller.scrollTop = 500; view.scroller.dispatchEvent(new Event("scroll"));
  nav(view.host, "Previous").click();
  // The browser's remaining scroll events do not cancel the explicit click.
  view.scroller.scrollTop = 450; view.scroller.dispatchEvent(new Event("scroll"));
  await settle(); expect(highlighted(view.host)).toBeUndefined();
  await vi.advanceTimersByTimeAsync(250); await settle();
  expect(highlighted(view.host)).toBe("item-s1");
  expect(view.host.querySelector("#item-s1")!.getBoundingClientRect().top).toBe(0);
});

function previewRow(computer: string) {
  const row = rowOut(computer, 1, { cwd: "/work" });
  catalog.applyBatch({ ...emptyBatch(), upserts: [row] });
  onTestFinished(() => catalog.applyBatch({ ...emptyBatch(), replaces: [{ computer, rows: [] }] }));
  return catalog.rowId(computer, row.key);
}

it("keeps visible previews subscribed while unrelated catalog pages arrive", async () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const cancel = vi.fn();
  const preview = vi.spyOn(mediaStore, "previewMedia").mockImplementation(() => cancel);
  const view = mount();
  const computer = "preview-peer";
  previewRow("other-peer");
  const key = previewRow(computer);
  view.setTarget(key);
  view.setRows(events(1, 4).map(e => ({ ...e, detail: `[preview](file${e.seq}.png)` })));
  await settle();
  expect(preview).toHaveBeenCalledTimes(4);
  expect(preview).toHaveBeenCalledWith(expect.objectContaining({ sessionKey: key, computer, cwd: "/work" }), "file1.png");
  for (let page = 0; page < 8; page++) {
    const upserts = Array.from({ length: 16 }, (_, i) => rowOut(computer, 2 + page * 16 + i));
    catalog.applyBatch({ ...emptyBatch(), upserts });
  }
  expect(cancel).not.toHaveBeenCalled();
  expect(preview).toHaveBeenCalledTimes(4);

  const changed = rowOut(computer, 1, { cwd: "/other" });
  catalog.applyBatch({ ...emptyBatch(), upserts: [changed] });
  expect(cancel).toHaveBeenCalledTimes(4);
  expect(preview).toHaveBeenCalledWith(expect.objectContaining({ sessionKey: key, cwd: "/other" }), "file1.png");
  catalog.applyBatch({ ...emptyBatch(), removes: [changed] });
  expect(cancel).toHaveBeenCalledTimes(8);
  expect(view.scroller.querySelector(".media-strip")).toBeNull();
  catalog.applyBatch({ ...emptyBatch(), upserts: [changed] });
  expect(preview).toHaveBeenCalledTimes(12);
});

it("removes reply previews on revision and disable without changing the message", async ({ onTestFinished }) => {
  const id = "activity.reply-media";
  onTestFinished(async () => { await setExtensionEnabled(id, true); });
  vi.stubGlobal("IntersectionObserver", undefined);
  const cancel = vi.fn();
  const preview = vi.spyOn(mediaStore, "previewMedia").mockImplementation(() => cancel);
  const view = mount();
  view.setTarget(previewRow(""));
  const detect = vi.spyOn(media, "mediaReferences");
  const revise = async (file: string) => {
    view.setRows([
      own(1, { detail: "[own](own.png)" }),
      { ...events(2, 1)[0], detail: "[parent](parent.png)", inherited_from: "parent" },
      { ...events(3, 1)[0], detail: `Result [preview](${file})` },
    ]);
    await settle();
  };
  await revise("first.png");
  expect(preview).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ sessionKey: view.target() }), "first.png");
  await revise("second.png");
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(view.scroller.querySelector(".media-name")?.textContent).toBe("second.png");
  await setExtensionEnabled(id, false); await settle();
  expect(cancel).toHaveBeenCalledTimes(2);
  expect(view.scroller.querySelector(".media-strip")).toBeNull();
  detect.mockClear();
  await revise("latest.png");
  expect(view.scroller.querySelector("#item-s3 .act-body")?.textContent).toContain("Result preview");
  expect(detect).not.toHaveBeenCalled();
  expect(preview).toHaveBeenCalledTimes(2);
  await setExtensionEnabled(id, true); await settle();
  expect(detect).toHaveBeenCalledTimes(1);
  expect(view.scroller.querySelector(".media-name")?.textContent).toBe("latest.png");
  view.setRows([]); await settle();
  expect(cancel).toHaveBeenCalledTimes(3);
});

it("replays only the active group's finished results and retires old previews with its scope", async ({ onTestFinished }) => {
  const id = "activity.tool-media";
  onTestFinished(async () => { restoreSettings(); await setExtensionEnabled(id, true); });
  await setSetting("workspace/activityDetailedOutput", true, { persist: false });
  vi.stubGlobal("IntersectionObserver", undefined);
  const cancel = vi.fn();
  const preview = vi.spyOn(mediaStore, "previewMedia").mockImplementation(() => cancel);
  const detect = vi.spyOn(media, "toolMedia");
  const view = mount();
  view.setTarget(previewRow(""));
  const other = previewRow("other");
  const result = (file: string): ActivityEvent => ({ seq: 4, type: "PostToolUse", tool: "Bash", detail: "Saved /" + file + ".png" });
  const revise = (file: string) => view.setRows([
    { ...result("parent"), seq: 1, inherited_from: "parent" },
    { ...result("pending"), seq: 2, type: "PreToolUse" },
    { ...result("remote"), seq: 3, tool: "web_fetch" },
    result(file),
  ]);
  revise("first"); await settle();
  expect(detect).toHaveBeenCalledExactlyOnceWith([{ tool: "Bash", detail: "Saved /first.png" }]);
  expect(preview).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ sessionKey: view.target() }), "/first.png");
  revise("early");
  await setExtensionEnabled(id, false); await settle();
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(view.scroller.querySelector(".media-strip")).toBeNull();
  expect(view.scroller.querySelector(".act-tools-head")).not.toBeNull();
  expect(detect).toHaveBeenCalledTimes(1);
  revise("queued");
  await setExtensionEnabled(id, true);
  batch(() => { view.setTarget(other); revise("final"); });
  await settle();
  expect(preview).toHaveBeenCalledTimes(2);
  expect(preview).toHaveBeenLastCalledWith(expect.objectContaining({ sessionKey: other }), "/final.png");
  expect(view.scroller.querySelector(".media-name")?.textContent).toBe("final.png");
  revise("fixed"); await settle();
  expect(view.scroller.querySelector(".media-name")?.textContent).toBe("fixed.png");
  expect(cancel).toHaveBeenCalledTimes(2);
  view.setRows([]); await settle();
  expect(cancel).toHaveBeenCalledTimes(3);
  expect(view.loadOlder).not.toHaveBeenCalled();
});

it("keeps a link, a voice note and its transcript in one card when the terminal echo arrives", async () => {
  const request = "00000000-0000-4000-8000-000000000022";
  const scope = { conversation_id:"conversation", run_id:"run" };
  vi.spyOn(ui, "selected").mockReturnValue({ key: "first-" + serial, runId: scope.run_id,
    conversationId: scope.conversation_id, agent: "codex", state: "running" } as Session);
  const view = mount(false, () => ({ ...scope, archive_id:null, computer:"", name:"codex/example/test" }));
  const fetch = vi.spyOn(bridge, "attachmentMedia").mockResolvedValue(new ArrayBuffer(128));
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  const copy = vi.spyOn(bridge, "copyVerbatim").mockResolvedValue();
  const caption = "https://example.invalid/support/35", words = "Посмотри комментарии пользователя";
  const name = `zerus-voice-${request}-${new TextEncoder().encode(words).length}-${"1e".repeat(16)}.wav`;
  const detail = `${caption}\n\nVoice 1\n${words}`;
  const raw = detail + `\n\nRead the attached file at "/fixture/attachments/message-A123/01-${name}"`;
  const at = 1_793_000_021;
  const receipt = { ...scope, message_id: request, source: "hgs_delivery", type: "UserPromptSubmit",
    codex_terminal: true, at, detail, submitted_text: raw, attachments: [
      { request_id: request, index: 0, name, reference: "", bytes: 128044, mime: "audio/wav" },
    ] };
  view.setSummary({ ...scope, agent:"codex", attachment_messages:[receipt] });
  await settle();
  view.setRows([...events(1), { run_id: scope.run_id, type:"UserPromptSubmit", seq:22, at:at + .5,
    codex_activity_turn:"native-turn", detail:raw, message_text:raw, message_text_truncated:false }]);
  await settle();
  const cards = view.host.querySelectorAll(".act-msg.k-user");
  expect(cards).toHaveLength(1);
  const card = cards[0];
  expect(card.querySelectorAll(".recording-strip .vp-btn")).toHaveLength(1);
  expect(card.querySelector(".vm-text")?.textContent).toBe(words);
  expect(card.querySelector("a")?.textContent).toBe(caption);
  expect(card.textContent).not.toMatch(/Voice 1|Read the attached file|\.wav|\/fixture/);
  expect(fetch).not.toHaveBeenCalled();
  const toggle = card.querySelector<HTMLButtonElement>(".vm-tbtn")!;
  toggle.click();
  await settle();
  expect(card.querySelector(".vm-text")).toBeNull();
  card.querySelector<HTMLButtonElement>(".act-copy")!.click();
  expect(copy).toHaveBeenCalledWith(caption + "\n\n" + words);
  toggle.click();
  await settle();
  expect(card.querySelector(".vm-text")?.textContent).toBe(words);
  card.querySelector<HTMLButtonElement>(".vp-btn")!.click();
  await settle();
  expect(fetch).toHaveBeenCalledWith("", expect.objectContaining({request_id:request,index:0,conversation_id:"conversation"}), false);
  expect(play).toHaveBeenCalledOnce();
});

it.each([["a".repeat(241)], ["first", "second"]])("starts long notes and series collapsed (%#)", async (...words) => {
  const id = "00000000-0000-4000-8000-000000000022";
  const view = mount();
  const detail = words.map((word, i) => `Voice ${i+1}\n${word}`).join("\n\n");
  const attachments = words.map((word, index) => ({ request_id:id, index, mime:"audio/wav", bytes:96044,
    name:`zerus-voice-${id.slice(0,-1)}${index}-${word.length}-${"1e".repeat(16)}.wav` }));
  view.setRows([...events(1), { type:"UserPromptSubmit", detail, at:1793000021, seq:22, attachments }]);
  await settle();
  const toggles = view.host.querySelectorAll<HTMLButtonElement>(".recording-strip .vm-tbtn");
  expect(toggles).toHaveLength(words.length);
  expect(view.host.querySelector(".vm-text")).toBeNull();
  toggles[0].click();
  expect(view.host.querySelector(".vm-text")?.textContent).toBe(words[0]);
});

it("plays a mixed video only on demand in its original text and file row", async () => {
  const id = "00000000-0000-4000-8000-000000000022";
  const scope = { conversation_id:"conversation", run_id:"run" };
  const view = mount(false, () => ({ ...scope, archive_id:null, computer:"", name:"codex/example/test" }));
  const fetch = vi.spyOn(bridge, "attachmentMedia").mockResolvedValue(new ArrayBuffer(128));
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  view.setRows([...events(1), { ...scope, type:"UserPromptSubmit", detail:"Review log\n\nVideo 1\nhello", at:1793000021, seq:22,
    attachments:[
      {request_id:id,index:0,mime:"text/plain",name:"example.log",bytes:14},
      {request_id:id,index:1,mime:"video/mp4",name:`zerus-video-${id}-5-4000.mp4`,bytes:36000},
    ] }]);
  await settle();
  expect(view.host.querySelectorAll(".act-msg.k-user")).toHaveLength(1);
  const row = view.host.querySelector(".act-msg.k-user")!;
  expect(row.textContent).toContain("Review log");
  expect(row.textContent).toContain("example.log");
  expect(row.textContent).not.toContain("hello");
  expect(fetch).not.toHaveBeenCalled();
  row.querySelector<HTMLButtonElement>(".vm-tbtn")!.click();
  expect(row.querySelector(".vm-text")?.textContent).toBe("hello");
  row.querySelector<HTMLButtonElement>(".vm-poster")!.click();
  await settle();
  expect(fetch).toHaveBeenCalledWith("", expect.objectContaining({request_id:id,index:1,conversation_id:"conversation"}), true);
  expect(play).toHaveBeenCalledOnce();
});

it("keeps the playable voice card while recognition finishes and the terminal reports the prompt", async () => {
  const id = "00000000-0000-4000-8000-000000000022";
  const scope = { conversation_id: "conversation", run_id: "run" };
  const view = mount(false, () => ({ ...scope, archive_id: null, computer: "", name: "codex/example/test" }));
  const audio = { request_id: id, index: 0, duration_ms: 4224 };
  const voice = { id, ...scope, created_at: 1_793_000_021, revision: 2, state: "transcribing", audio };
  const row = { source: "hgs_voice", type: "UserMessage", message_id: id, request_id: id, at: voice.created_at, voice };
  view.setSummary({ ...scope, voice_messages: [row] });
  await settle();
  const player = () => view.host.querySelector<HTMLButtonElement>(".media .vp-btn");
  const state = () => view.host.querySelector(".vm-state")?.getAttribute("data-state");
  expect(player()?.disabled).toBe(false);
  expect(state()).toBe("transcribing");
  const original = player()!;
  const fetch = vi.spyOn(bridge, "attachmentMedia").mockResolvedValue(new ArrayBuffer(128));
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  original.click();
  await settle();
  expect(fetch).toHaveBeenCalledWith("", expect.objectContaining({ request_id: id, index: 0, conversation_id: "conversation" }), false);
  expect(play).toHaveBeenCalledOnce();
  await read(view.scroller, 595);
  const sent = { ...row, voice: { ...voice, revision: 6, state: "submitted", transcript: "Go ahead", native_binding: { journal_seq: 22 } } };
  view.setSummary({ ...scope, voice_messages: [sent] });
  await settle();
  expect(state()).toBe("submitted");
  expect(player()).toBe(original);
  view.setRows([...events(1), { ...scope, type: "UserPromptSubmit", detail: "Go ahead", at: voice.created_at + 5, seq: 22,
    codex_terminal_request_id: id }]);
  await settle();
  expect(view.scroller.scrollTop).toBe(595);
  expect(view.host.querySelectorAll(".act-msg.k-user")).toHaveLength(1);
  expect(player()?.disabled).toBe(false);
  expect(view.host.querySelector(".vm-text")).toBeNull();
  view.host.querySelector<HTMLButtonElement>(".vm-tbtn")!.click();
  await settle();
  expect(view.host.querySelector(".vm-text")?.textContent).toBe("Go ahead");
});

it("reveals the exact linked row in a live source supplied by SessionDetail", async () => {
  const view = mount();
  await settle();
  const key = view.target();
  vi.spyOn(ui, "selected").mockReturnValue({ key, runId: "run", conversationId: "conversation", state: "running" } as Session);
  try {
    setLinkedPosition({ key, run: "run", conversation: "conversation", seq: 5, expires: Date.now() + 15000 });
    await settle();
    expect(view.host.querySelector(".act-own-highlight")?.textContent).toContain("Reply 5");
    expect(following()).toBe(false);
    expect(view.loadOlder).not.toHaveBeenCalled();
    setLinkedPosition({ key, run: "other", conversation: "conversation", seq: 9, expires: Date.now() + 15000 });
    await settle();
    expect(view.host.querySelector(".act-own-highlight")?.textContent).toContain("Reply 5");
    view.setSummary({ provider_messages: [{ type: "AgentMessage", detail: "Task created", at: 500,
      source: "codex_transcript", message_id: "msg_task" }] });
    await settle();
    setLinkedPosition({ key, run: "run", conversation: "conversation", rowId: "pcodex_transcript:AgentMessage:msg_task", expires: Date.now() + 15000 });
    await settle();
    expect(view.host.querySelector(".act-own-highlight")?.textContent).toContain("Task created");
    expect(view.loadOlder).not.toHaveBeenCalled();
  } finally { setLinkedPosition(undefined); }
});
