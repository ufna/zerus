// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import type { Row } from "./model";
import type { Session } from "./types";

// A strip tile carries its session's state in its frame, as Qt's paintStripCard
// (SessionCardDelegate.h:611-613 at 7aeb1a0af), including Mark needs attention.

const fixture = vi.hoisted(() => ({ rows: () => [] as Row[], pointerDrag: false }));
vi.mock("../../bridge", async (original) => ({
  ...await original<object>(),
  advisorBinding: vi.fn(),
  externalChat: vi.fn().mockResolvedValue({}),
  gitRows: vi.fn().mockResolvedValue(undefined),
  moveToProject: vi.fn().mockResolvedValue({ outcome: "done", conflicts: 0 }),
}));
vi.mock("../lib/pointerDrag", async (original) => ({
  ...await original<object>(),
  get POINTER_DRAG() { return fixture.pointerDrag; },
}));
vi.mock("./model", async (original) => ({ ...await original<object>(), listRows: () => fixture.rows(), listParts: () => [fixture.rows()] }));
import { useSessionViewport } from "./list-viewport.testing";
useSessionViewport();
import { SessionList } from "./SessionList";
import { applyBatch, catalog } from "../../store/catalog";
import { emptyBatch, type MachineMeta } from "../../types";
import { applyMachines } from "../../store/machines";
import { menu, selectedKey, setMenu, setPage, setPeek, setSelectedKey, setStripMode } from "../../store/ui";
import { dragItem, setDragItem } from "./organize";
import { receive } from "../../store/session";
import { advisorBinding, externalChat, moveToProject, type ChatView } from "../../bridge";
import { setExtensionEnabled } from "../../extensions/registry";
import { telegram } from "../../extensions/messaging/telegram";
import { createChatView } from "../../store/externalChat";
import { listReveal, listRevealPulse } from "../../store/listReveal";

const KEY = "\nrun:tile";
let dispose: (() => void) | undefined;
let host!: HTMLElement;
const settle = async () => { for (let i = 0; i < 12; i++) await Promise.resolve(); };
const tile = (extra: Partial<Session>): Row => ({
  type: "card", id: KEY, session: { ...catalog.rows[KEY], ...extra } as Session, expandable: false, expanded: false, compactRow: false,
});
const frame = async (extra: Partial<Session>) => {
  fixture.rows = () => [tile(extra)];
  dispose = render(() => createComponent(SessionList, {}), host);
  await settle();
  return host.querySelector(".strip-tile")?.getAttribute("data-frame");
};

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  setPage("sessions"); setPeek(false); setStripMode(true);
  applyBatch({ ...emptyBatch(), replaces: [{ computer: "", rows: [{
    computer: "", key: "run:tile", row: { name: "codex/fixture/tile", agent: "codex", status: "ready", state: "running", cwd: "/fixture/tile", run_id: "tile" },
  }] }] });
  host = document.createElement("div"); document.body.append(host);
});
afterEach(() => {
  dispose?.(); dispose = undefined; document.body.replaceChildren();
  fixture.pointerDrag = false; vi.mocked(moveToProject).mockClear();
  vi.mocked(advisorBinding).mockReset();
  vi.mocked(externalChat).mockReset().mockResolvedValue({} as ChatView);
  setSelectedKey(undefined);
  setStripMode(false); setPeek(false); setMenu(undefined); setDragItem(undefined); vi.unstubAllGlobals();
});

describe("collapsed session list tiles", () => {
  it("withdraws a clean Git tooltip under the pointer when the computer disconnects", async () => {
    applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }],
      upserts: [{ computer: "", key: "run:tile", row: { name: "codex/fixture/tile", agent: "codex",
        status: "ready", state: "running", run_id: "tile", cwd: "/fixture/tile", git_root: "/fixture/tile",
        branch: "topic", git_metadata_state: "ok" } }] });
    setSelectedKey(KEY);
    await frame({});
    applyBatch({ ...emptyBatch(), git: [{ computer: "", key: "/fixture/tile", kind: "state", payload: { value: {
      state: "ok", root: "/fixture/tile", branch: "topic", upstream: "origin/topic",
      changed_files: 0, behind: 0, ahead: 0, remote_state: "verified", remote_age_seconds: 1,
    } } }] });
    await settle();
    const tile = host.querySelector<HTMLElement>(".strip-tile")!;
    expect(tile.title).toContain("Branch matches");
    tile.dispatchEvent(new Event("pointerenter"));
    applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "reconnecting", attempt: 1 }] });
    await settle();
    expect(tile.title).toContain("Last known Git status");
    expect(tile.title).not.toContain("Branch matches");
  });

  it("frames a session marked as needing attention in the attention colour", async () => {
    expect(await frame({ reviewLater: true, unreadReply: false })).toBe("attention");
  });

  it("frames a muted mark grey and an unmarked ready session neutral", async () => {
    expect(await frame({ reviewLater: true, muted: true, unreadReply: false })).toBe("muted");
    dispose?.(); host.replaceChildren();
    expect(await frame({ reviewLater: false, unreadReply: false })).toBe("neutral");
  });
});

it.each(["regular", "compact", "strip"] as const)("opens the exact Advisor from the %s row", async (layout) => {
  const requester = "requester-id";
  const advisor = "advisor-id";
  const bindingId = "advisor-binding";
  applyBatch({ ...emptyBatch(), replaces: [{ computer: "", rows: [
    { computer: "", key: "run:tile", row: { name: "codex/fixture/tile", agent: "codex", status: "ready",
      state: "running", session_id: requester, advisor_binding_id: bindingId, run_id: "tile" } },
    { computer: "", key: "run:advisor", row: { name: "codex/fixture/advisor", agent: "codex", status: "ready",
      state: "running", session_id: advisor, run_id: "advisor" } },
    { computer: "", key: "run:namesake", row: { name: "codex/fixture/advisor", agent: "codex", status: "ready",
      state: "running", session_id: "other-session", run_id: "namesake" } },
  ] }] });
  vi.mocked(advisorBinding).mockResolvedValue({ binding: {
    id: bindingId, machine: "fixture", at: 1, authorized_by: null,
    advisor: { name: "codex/fixture/advisor", session_id: advisor, agent: "codex", account: "",
      run: "advisor", conversation: "", reference: "" },
  } });
  setSelectedKey("\nrun:namesake");
  setStripMode(layout === "strip");
  fixture.rows = () => [{ ...tile({}), compactRow: layout === "compact" } as Row];
  dispose = render(() => createComponent(SessionList, {}), host);
  await settle();
  const badge = host.querySelector<HTMLButtonElement>("button.sc-advisor")!;
  expect(badge.parentElement?.closest("button")).toBeNull();
  expect(advisorBinding).not.toHaveBeenCalled();
  badge.dispatchEvent(new Event("pointerenter"));
  await vi.waitFor(() => expect(badge.title).toContain("codex/fixture/advisor"));
  vi.mocked(advisorBinding).mockClear();
  badge.click();
  await vi.waitFor(() => expect(selectedKey()).toBe("\nrun:advisor"));
  expect((listReveal() ?? listRevealPulse())?.row).toBe("\nrun:advisor");
  expect(advisorBinding).toHaveBeenCalledExactlyOnceWith("", requester);
});

const header = (project: string): Row => ({
  type: "header", id: `h:${project}`, project, name: project, color: null, palette: 0, collapsed: false, total: 1, attention: 0, unread: 0, working: 0,
});
const open = async (rows = [header("alpha"), tile({})]) => {
  fixture.rows = () => rows;
  dispose = render(() => createComponent(SessionList, {}), host);
  await settle();
};
const drag = (type: string, target: Element) => {
  const event = new DragEvent(type, { bubbles: true, cancelable: true, clientX: 4, clientY: 100 });
  // happy-dom keeps no dataTransfer from the event's init.
  Object.defineProperty(event, "dataTransfer", { value: { setData() {}, getData: () => "", effectAllowed: "", dropEffect: "" } });
  target.dispatchEvent(event);
  return event;
};
const openMove = async () => {
  receive({ ...emptyBatch(), grouping: {
    loaded: true, default_project: "alpha", ready: true, reason: "", busy: false,
    status: "", status_error: false, conflicts: 0,
    headers: ["alpha", "beta"].map((id) => ({
      id, name: id, color: null, accessible: true, collapsed: false, is_default: id === "alpha", palette: 0,
    })),
  } });
  await open([header("alpha"), tile({}), header("beta")]);
  return {
    tile: host.querySelector(".strip-tile")!,
    destination: host.querySelector('[data-key="h:beta"] .strip-band')!,
  };
};

describe("organising in the collapsed session list", () => {
  it("opens the project's own menu, with New session, on a right click", async () => {
    receive({ ...emptyBatch(), grouping: { loaded: true, default_project: "alpha", headers: [{ id: "alpha", name: "alpha", color: null, accessible: true, collapsed: false, is_default: true, palette: 0 }],
      ready: false, reason: "", busy: false, status: "", status_error: false, conflicts: 0 } });
    await open();
    host.querySelector(".strip-band")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    const labels = (menu()?.items ?? []).map((item) => ("label" in item ? item.label : ""));
    expect(labels).toContain("New session…");
  });

  it("drags sessions and projects with a drop marker in the strip", async () => {
    await open();
    const tileButton = host.querySelector(".strip-tile")!, band = host.querySelector(".strip-band")!;
    expect([tileButton.getAttribute("draggable"), band.getAttribute("draggable")]).toEqual(["true", "true"]);
    drag("dragstart", tileButton);
    expect(dragItem()).toEqual({ kind: "session", id: KEY });
    expect(drag("dragover", tileButton).defaultPrevented).toBe(true);
    await settle();
    expect(host.querySelector(".strip-scroll .drop-line, .strip-scroll .drop-box")).not.toBeNull();
    setDragItem(undefined);
    drag("dragstart", band);
    expect(dragItem()).toEqual({ kind: "group", id: "alpha" });
  });

  it("moves the dragged session to another project on drop", async () => {
    const { tile, destination } = await openMove();
    drag("dragstart", tile);
    drag("dragover", destination);
    expect(moveToProject).not.toHaveBeenCalled();
    expect(drag("drop", destination).defaultPrevented).toBe(true);
    expect(moveToProject).toHaveBeenCalledExactlyOnceWith(["\ncodex/fixture/tile"], "beta", null);
    expect(dragItem()).toBeUndefined();
  });

  it("moves the session on pointer release when native drag events are unavailable", async () => {
    fixture.pointerDrag = true;
    const { tile, destination } = await openMove();
    const scroll = host.querySelector(".strip-scroll")!;
    vi.spyOn(scroll, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 100, 400));
    const hit = vi.spyOn(document, "elementFromPoint").mockReturnValue(destination);
    const pointer = (type: string, clientY: number, buttons: number) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: 1, isPrimary: true, clientX: 20, clientY, buttons,
    });
    try {
      expect(tile.hasAttribute("draggable")).toBe(false);
      tile.dispatchEvent(pointer("pointerdown", 80, 1));
      window.dispatchEvent(pointer("pointermove", 200, 1));
      expect(dragItem()).toEqual({ kind: "session", id: KEY });
      expect(moveToProject).not.toHaveBeenCalled();
      window.dispatchEvent(pointer("pointerup", 200, 0));
      // Browsers finish the drag with a click. Consume the one-shot capture listener in this test.
      tile.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
      expect(moveToProject).toHaveBeenCalledExactlyOnceWith(["\ncodex/fixture/tile"], "beta", null);
      expect(dragItem()).toBeUndefined();
    } finally {
      window.dispatchEvent(pointer("pointercancel", 200, 0));
      hit.mockRestore();
    }
  });

  it("drags in the list that opens over the strip", async () => {
    setPeek(true);
    await open();
    drag("dragstart", host.querySelector(".sp-panel.overlay .rowhit")!);
    expect(dragItem()).toEqual({ kind: "session", id: KEY });
  });
});

const linked = { computer: "", machine: "host", session: "s", conversation: "c", chat: "Group A" };
const summary = { bindings: [linked] } as ChatView;

it.each(["regular", "compact", "strip"] as const)("selects the session when clicking the passive chat badge in the %s layout", async layout => {
  vi.mocked(externalChat).mockResolvedValue(summary);
  setStripMode(layout === "strip");
  const row = { ...tile({ sessionId: "s", conversationId: "c", runId: "resumed", muted: true }), compactRow: layout === "compact" };
  fixture.rows = () => [row as Row];
  setSelectedKey("another");
  dispose = render(() => createComponent(SessionList, {}), host);
  await settle();
  const slot = { regular: ".sc-tile", compact: ".cc-tile", strip: ".st-provider" }[layout];
  const badge = host.querySelector<HTMLElement>(slot + " > .sc-chat")!;
  expect(badge.title).toBe("Telegram — Group A");
  expect(badge.closest("button, [role=button]")).toBeNull();
  expect(badge.hasAttribute("tabindex")).toBe(false);
  badge.querySelector("svg")!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  expect(selectedKey()).toBe(KEY);
  expect(externalChat).toHaveBeenCalledExactlyOnceWith("messaging.telegram", { op: "bindings" });
});

it.each([["project", "Project override"], ["session", "Session override"], ["global", "All projects"]] as const)(
  "exposes the %s destination in the badge even without color", async (scope, label) => {
    vi.mocked(externalChat).mockResolvedValue({ ...summary, bindings: [{ ...linked, scope }] });
    fixture.rows = () => [tile({ sessionId: "s", conversationId: "c" }) as Row];
    dispose = render(() => createComponent(SessionList, {}), host);
    await settle();
    const badge = host.querySelector<HTMLElement>(".sc-chat")!;
    expect(badge.dataset.scope).toBe(scope);
    expect(badge.getAttribute("aria-label")).toContain(label);
  });

it("tracks confirmations and persisted unlinks even if the group leave call fails", async () => {
  let linkedNow = false;
  vi.mocked(externalChat).mockImplementation(async (_, cmd) => {
    if (cmd.op === "confirm") linkedNow = true;
    if (cmd.op === "unlink") { linkedNow = false; throw new Error("leave failed"); }
    if (cmd.op === "bindings" && linkedNow) return summary;
    return {} as ChatView;
  });
  fixture.rows = () => [tile({ sessionId: "s", conversationId: "c" })];
  let view!: ReturnType<typeof createChatView>;
  dispose = render(() => {
    view = createChatView(telegram, { computer: "", session: "s", conversation: "c", run: "tile" });
    return createComponent(SessionList, {});
  }, host);
  await settle();
  expect(host.querySelector(".sc-chat")).toBeNull();
  await view.run({ op: "confirm", ticket: "ticket" });
  await settle();
  expect(host.querySelector(".st-provider > .sc-chat")).toBeTruthy();
  await view.run({ op: "unlink", key: "key" });
  await settle();
  expect(host.querySelector(".sc-chat")).toBeNull();
});

it("ignores late responses after the adapter is disabled and checks the exact conversation on reactivation", async () => {
  let resolve!: (value: ChatView) => void;
  vi.mocked(externalChat).mockImplementationOnce(() => new Promise<ChatView>(done => { resolve = done; })).mockResolvedValue(summary);
  await frame({ sessionId: "s", conversationId: "changed" });
  try {
    await setExtensionEnabled("messaging.telegram", false);
    resolve(summary);
    await settle();
    expect(host.querySelector(".sc-chat")).toBeNull();
  } finally { await setExtensionEnabled("messaging.telegram", true); }
  await settle();
  expect(externalChat).toHaveBeenCalledTimes(2);
  expect(host.querySelector(".sc-chat")).toBeNull();
});

it("follows a linked computer across aliases and skips a different machine reusing the alias", async () => {
  vi.mocked(externalChat).mockResolvedValue(summary);
  const machines = (local: string) => applyMachines({ ...emptyBatch(), machines: [
    { computer: "", machine: { machine_id: local } as MachineMeta },
    { computer: "peer", machine: { machine_id: "host" } as MachineMeta },
  ] });
  const session = { sessionId: "s", conversationId: "c" };
  fixture.rows = () => [tile(session), { ...tile({ ...session, computer: "peer" }), id: "peer\nrun:tile" }];
  try {
    machines("changed");
    dispose = render(() => createComponent(SessionList, {}), host);
    await settle();
    expect(host.querySelectorAll(".strip-tile .sc-chat")).toHaveLength(1);
    expect(host.querySelector(".strip-tile .sc-chat")?.closest<HTMLElement>(".vrow")?.dataset.key).toBe("peer\nrun:tile");
    machines("host");
    await settle();
    expect(host.querySelectorAll(".strip-tile .sc-chat")).toHaveLength(2);
    expect(externalChat).toHaveBeenCalledTimes(1);
  } finally {
    applyMachines({ ...emptyBatch(), computers: ["", "peer"].map(computer => ({ computer, status: "ended", attempt: 0 })) });
  }
});

it("shows project destinations before any session connects, using one snapshot and updating on unlink", async () => {
  const shared = { project: null, key: "g", title: "Workspace", automatic: true };
  const design = { project: "alpha", key: "p", title: "Studio", automatic: false };
  let forums = [shared, design];
  vi.mocked(externalChat).mockImplementation(async (_, cmd) => {
    if (cmd.op === "remove_forum") forums = [shared];
    return { forums } as ChatView;
  });
  setStripMode(false);
  await open([header("alpha"), header("beta")]);
  const badges = () => [...host.querySelectorAll<HTMLElement>(".group-band .project-chat")];
  expect(badges().map(el => el.dataset.scope)).toEqual(["project", "global"]);
  expect(badges()[0].title).toContain("Studio");
  expect(badges()[0].title).toContain("Connect sessions manually");
  expect(badges()[1].title).toContain("New sessions connect automatically");
  expect(externalChat).toHaveBeenCalledExactlyOnceWith("messaging.telegram", { op: "bindings" });
  let view!: ReturnType<typeof createChatView>;
  const close = render(() => { view = createChatView(telegram); return null; }, document.createElement("div"));
  try {
    await settle();
    await view.run({ op: "remove_forum", key: "p" });
    await settle();
    expect(badges()[0].title).toContain("Workspace");
  } finally { close(); }
});
