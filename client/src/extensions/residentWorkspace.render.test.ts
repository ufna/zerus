// @vitest-environment happy-dom
import * as core from "@tauri-apps/api/core";
import { createComponent, createRoot, createSignal, type Component } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as bridge from "../bridge";
import * as i18n from "../i18n";
import * as ui from "../store/ui";
import * as visibility from "../store/visibility";
import { Rail } from "../ui/components/Rail";
import { ResidentScreen, ResidentTab } from "../ui/screens/ResidentServices";
import { ExtensionsSection } from "../ui/screens/settings/Extensions";
import type { Session } from "../ui/sessions/types";
import { setExtensionsPaused } from "./diagnostics";
import { packages } from "./packages";
import { residentEntries, residents, type Resident } from "./resident";
import { residentWorkspace } from "./residentWorkspace";
import { workspacePages, workspaceTabs } from "./workspace";

vi.mock(import("@tauri-apps/api/core"), async original => ({ ...await original(), invoke: vi.fn() }));

const uuid = (n: number) => `1234567${n}-1234-4321-8123-abcdefffffff`;
const target = { name: "codex/example/one", sessionId: uuid(1), runId: uuid(2), conversationId: uuid(3) };
const row = { ...target, computer: "", state: "running" } as Session;
const pin = { generation: uuid(4), revision: 1 };
const proposal = { token: uuid(5), text: "zerus://session?example" };
const replySuffix = ` Reply using hgs extension resident reply ${proposal.token} CODE`;
const ask = { token: proposal.token, text: `Review <patch>.${replySuffix}` };
const sent = { token: uuid(9), outcome: "accepted" } as const;
const disclosure = "The recipient can return one numeric code to this extension. No conversation text is shared.";
const interruption = { token: uuid(5), text: "Superseded <job>", interrupt: "1793000000.1234567" };
const interrupted = { token: interruption.token, outcome: "accepted", interrupt: interruption.interrupt } as const;
const start = { folder: "/example/project", account: "example-account", tag: `service-${proposal.token}` };
const launch = { token: proposal.token, text: "Review <img src=x> in another session", start };
const worktree = { folder: "/example/project-work-12345675", branch: "work-12345675" };
const plan = { ...worktree, base: "ab".repeat(20) };
const separate = { ...launch, start: { ...start, worktree: plan } };
const created = { name: `codex/example/${start.tag}`, sessionId: uuid(6), runId: uuid(7), conversationId: uuid(8) };
const launched = { token: launch.token, outcome: "accepted", start: true, session: created.name } as const;
const ready = { last: launched, follow: { state: "ready", target: created } } as const;
const active = {
  last: launched, follow: { state: "active" }, target: created, pin: { ...pin, revision: 2 },
} as const;
const messageReady = { ...ready, follow: { ...ready.follow, message: true } } as const;
const switched = { ...active, follow: { ...active.follow, message: true }, last: { ...launched, worktree } } as const;
const message = { text: "Review <patch> for me.", token: uuid(9) };
const settled = {
  ...switched, follow: { ...switched.follow, creation: switched.last },
  last: { token: message.token, outcome: "accepted" },
} as const;
const switchButton = () => button("Review and switch…");
const item: Resident = {
  id: "fixture.steps", sha256: "6".repeat(64), pin, target, enabled: true, status: "idle",
  page: { title: "Steps", rows: [{ label: "State", value: "<img src=x>" }], actions: [{ id: 8, label: "Advance" }] },
  tab: { title: "Current step", rows: [], actions: [{ id: 9, label: "Hold" }] },
  pending: null, admitted: false, last: null,
};
const reply = (patch: Partial<Resident> = {}) => ({ entries: [{ ...item, ...patch }] });
const watch = (index: number, status: Resident["status"] = "idle") => ({
  target: {
    name: `codex/example/watch-${index}`,
    sessionId: uuid(1).replace("1234-", `234${index}-`),
    runId: uuid(2).replace("1234-", `234${index}-`),
    conversationId: uuid(3).replace("1234-", `234${index}-`),
  },
  status,
});
const pair = { reply: true, secondary: watch(1) } as const;
const askSecond = { ...ask, recipient: "secondary" } as const;
const sentFirst = { ...sent, recipient: "primary" } as const;
const cleanup: (() => void)[] = [];
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };
const button = (label: string) => [...document.querySelectorAll("button")].find(b => b.textContent === label);
function setup() {
  vi.spyOn(packages, "supported").mockReturnValue(true);
  return vi.mocked(core.invoke).mockReset().mockResolvedValue(reply());
}
function mount(component: Component) {
  const target = document.body.appendChild(document.createElement("div"));
  cleanup.push(render(() => createComponent(component, {}), target));
  return target;
}
afterEach(async () => {
  for (const dispose of cleanup.splice(0)) dispose();
  await settle();
  residents.reset();
  document.body.replaceChildren();
  setExtensionsPaused(false);
  ui.setSubagentOpen(undefined);
  ui.setPage("sessions");
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("discloses a one-code reply for a single recipient and sends only the reviewed pin and token", async () => {
  const native = setup().mockResolvedValue(reply({ reply: true, pending: ask }));
  const screen = mount(ResidentScreen);
  await settle();
  const review = screen.querySelector(".resident-review")!;
  expect(review.querySelector("dt")?.textContent).toBe("Recipient");
  expect(review.querySelector("dd")?.textContent).toBe(target.name);
  expect(review.textContent).toContain(ask.text);
  expect(review.textContent).toContain(disclosure);
  expect(review.querySelector("patch, a")).toBeNull();
  native.mockClear().mockResolvedValue(reply({ reply: true, status: "busy", last: { ...sent, token: ask.token } }));
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "approve", pin, token: ask.token },
  });
  expect(screen.querySelector(".resident-card > p")?.textContent).toBe("Waiting for the recipient to reply.");
  native.mockResolvedValue(reply({ reply: true, last: { ...sent, token: ask.token }, replyCode: 65535 }));
  await residents.refresh();
  expect(screen.querySelector(".resident-card > p")?.textContent).toBe("The recipient returned code 65535.");
  expect(screen.querySelector(".resident-view")?.textContent).not.toContain("65535");
});

it("preserves the previous code outside the guest view on a second review in Russian", async () => {
  const catalog = (await import("../i18n.ru.json")).default;
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(catalog, "ru", source, ...args));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const service = { reply: true as const, last: sent, watch: [watch(1)] };
  const native = setup().mockResolvedValue(reply(service));
  const tab = mount(ResidentTab);
  await settle();
  expect(tab.textContent).toContain("Ждём ответа от получателя.");
  native.mockResolvedValue(reply({ ...service, replyCode: 2 }));
  await residents.refresh();
  expect(tab.textContent).toContain("Получатель передал код 2.");
  native.mockResolvedValue(reply({ ...service, replyCode: 2, pending: ask }));
  await residents.refresh();
  expect(tab.querySelector(".resident-card > p")?.textContent).toBe("В ответ на предыдущее сообщение получатель передал код 2.");
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(target.name);
  expect(tab.querySelector(".resident-review")?.textContent)
    .toContain("Получатель может передать расширению один числовой код. Текст переписки не передаётся.");
  expect(tab.textContent).not.toContain("Ждём ответа от получателя.");
});

it("never infers reply authority from message text or shows live waiting for an unavailable recipient", async () => {
  const native = setup().mockResolvedValue(reply({ pending: ask }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).not.toContain(disclosure);
  const service = { reply: true, last: sent } as const;
  for (const patch of [
    { last: sent }, { ...service, pending: ask }, { ...service, status: "paused" },
    { ...service, status: "fault" }, { ...service, status: "fault", enabled: false },
    { ...service, status: "waiting" }, { ...service, status: "offline" },
  ] as const) {
    native.mockResolvedValue(reply(patch));
    await residents.refresh();
    expect(screen.textContent).not.toContain("Waiting for the recipient to reply.");
  }
  native.mockResolvedValue(reply(service));
  await residents.refresh();
  expect(screen.textContent).toContain("Waiting for the recipient to reply.");
  native.mockRejectedValueOnce("busy");
  await residents.refresh();
  expect(screen.textContent).not.toContain("Waiting for the recipient to reply.");
});

it("requires a matching message token, recipient, reply grant and accepted receipt for a numeric code", () => {
  const parse = (patch: object) => residentEntries({ entries: [{ ...item, ...patch }] })[0];
  for (const value of [null, undefined, false, 1, "true"]) {
    expect(() => parse({ reply: value })).toThrow();
  }
  for (const value of [null, undefined, false, 0, -1, 1.5, 65536, "1"]) {
    expect(() => parse({ reply: true, last: sent, replyCode: value })).toThrow();
  }
  for (const fields of [
    { last: sent, replyCode: 1 }, { reply: true, replyCode: 1 },
    { reply: true, replyCode: 1, last: { ...sent, outcome: "refused" } },
    { reply: true, replyCode: 1, last: { ...sent, outcome: "unknown" } },
  ]) expect(() => parse(fields)).toThrow();
  for (const fields of [
    { target: { ...target, name: "claude/example/one" } }, { last: interrupted }, { last: launched }, active, ready,
    { pending: { ...ask, start } }, { pending: { ...ask, interrupt: interruption.interrupt } },
  ]) expect(() => parse({ reply: true, ...fields })).toThrow();
  for (const text of [
    "Review", replySuffix, " " + replySuffix, "Review " + replySuffix, ask.text + "!",
    ask.text.replace(ask.token, uuid(6)), ask.text.replace("CODE", "1"), "ж".repeat(201) + replySuffix,
  ]) expect(() => parse({ reply: true, pending: { ...ask, text } })).toThrow();
  const valid = { reply: true, last: sent, replyCode: 1, pending: { ...ask, text: "ж".repeat(200) + replySuffix } };
  expect(parse(valid)).toMatchObject(valid);
});

it("separates the possible recipients, observers, previous reply and exact next recipient on one tab", async () => {
  const observers = [watch(2, "busy"), watch(3)];
  const service = { ...pair, watch: observers, pending: askSecond, last: sentFirst, replyCode: 23 };
  const native = setup().mockResolvedValue(reply(service));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const tab = mount(ResidentTab);
  await settle();
  const visible = (s: Session) => workspaceTabs.find(t => t.id === "resident")!.entry(s).show;
  expect(visible(row)).toBe(true);
  for (const extra of [pair.secondary, ...observers]) expect(visible({ ...row, ...extra.target })).toBe(false);
  const [recipients, readOnly] = tab.querySelectorAll(".resident-watch");
  expect(recipients.querySelector("p")?.textContent).toBe("Possible recipients");
  expect([...recipients.querySelectorAll("dt bdi")].map(b => b.textContent)).toEqual([target.name, pair.secondary.target.name]);
  expect(readOnly.querySelector("p")?.textContent).toBe("Status only");
  expect([...readOnly.querySelectorAll("dt")].map(d => d.textContent)).toEqual(observers.map(o => o.target.name));
  const last = tab.querySelector(".resident-card > p")!;
  expect(last.querySelector("bdi")?.textContent).toBe(target.name);
  expect(last.textContent).toContain("The recipient returned code 23 for the previous message.");
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(pair.secondary.target.name);
  expect(tab.querySelector(".resident-review")?.textContent).toContain(disclosure);
  expect(button("Review and send…")?.disabled).toBe(false);
  native.mockClear().mockResolvedValue(reply({ ...service, admitted: true }));
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "approve", pin, token: ask.token },
  });
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(pair.secondary.target.name);
  expect(tab.querySelector(".resident-card > p bdi")?.textContent).toBe(target.name);
  expect(button("Review and send…")).toBeUndefined();
});

const snapshotButton = () => button("Send with text file…");
const snapshotSha256 = "ab".repeat(32);
const compareService = { ...pair, snapshot: true, compare: true } as const;
const compareButton = () => button("Compare file…");
const held = { ...sentFirst, snapshotSha256, compare: 1, comparison: "held" } as const;
const matched = { ...compareService, last: { ...held, comparison: "matched" }, replyCode: 1 } as const;
const saveCopy = () => button("Save matching copy…");
const exportRequest = { request: { op: "export", pin, token: held.token } };

it("accepts only a granted comparison code with a consistent sent copy and reply disposition", () => {
  const parse = (patch: object) => residentEntries({ entries: [{ ...item, ...patch }] })[0];
  const pending = { ...askSecond, compare: 65535 };
  for (const fields of [
    { pending }, { pending: askSecond }, { last: sentFirst, replyCode: 1 },
    { last: held }, { last: { ...held, comparison: "waiting" } },
    { last: { ...held, comparison: "matched" }, replyCode: 1 },
    { last: { ...held, comparison: "skipped" }, replyCode: 2, pending },
    { last: { ...held, comparison: "changed" }, pending },
  ]) expect(parse({ ...compareService, ...fields })).toMatchObject({ ...compareService, ...fields });
  for (const compare of [null, undefined, false, 1, "true"]) {
    expect(() => parse({ ...compareService, compare })).toThrow();
  }
  for (const compare of [null, undefined, false, true, 0, -1, 1.5, 65536, "1"]) {
    expect(() => parse({ ...compareService, pending: { ...pending, compare } })).toThrow();
    expect(() => parse({ ...compareService, last: { ...held, compare } })).toThrow();
  }
  for (const invalid of [
    { compare: true }, { ...pair, compare: true }, { ...pair, snapshot: true, last: held },
    { ...pair, snapshot: true, pending }, { pending: { ...ask, compare: 1 } },
    { last: { ...sent, snapshotSha256, compare: 1, comparison: "held" } },
  ]) expect(() => parse(invalid)).toThrow();
  for (const invalid of [
    { comparison: "held" }, { pending: { ...pending, comparison: "held" } },
    { pending: { ...pending, sample: [1] } }, { last: { ...held, path: "/example" } },
    { last: { ...held, outcome: "refused" } }, { last: { ...sentFirst, comparison: "held", compare: 1 } },
    { last: { ...sentFirst, snapshotSha256, compare: 1 } }, { last: { ...held, comparison: "other" } },
    { last: held, pending }, { last: { ...held, comparison: "waiting" }, pending },
    { last: held, replyCode: 1 }, { last: { ...held, comparison: "waiting" }, replyCode: 2 },
    { last: { ...held, comparison: "matched" } }, { last: { ...held, comparison: "matched" }, replyCode: 2 },
    { last: { ...held, comparison: "changed" }, replyCode: 1 }, { last: { ...held, comparison: "skipped" } },
    { last: { ...held, comparison: "skipped" }, replyCode: 1 },
  ]) expect(() => parse({ ...compareService, ...invalid })).toThrow();
});

it("requires a file for the flagged send and unlocks only comparison for a held reply", async () => {
  const pending = { ...askSecond, compare: 23 };
  const native = setup().mockResolvedValue(reply({ ...compareService, pending }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).toContain("Reply code 23 requires a matching file");
  expect(button("Review and send…")).toBeUndefined();
  expect(residents.can(residents.entries()[0], residents.entries()[0].page, { op: "approve" })).toBe(false);
  expect(button("Reject")?.disabled).toBe(false);
  const last = { ...held, token: ask.token, recipient: "secondary", compare: 23 } as const;
  native.mockClear().mockResolvedValue(reply({ ...compareService, last: { ...last, comparison: "waiting" } }));
  snapshotButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "snapshot", pin, token: ask.token },
  });
  expect(screen.textContent).toContain("Code 23 requires a file comparison.");
  expect(compareButton()).toBeUndefined();
  expect(button("Advance")).toBeUndefined();
  native.mockResolvedValue(reply({ ...compareService, last, secondary: watch(1, "offline") }));
  await residents.refresh();
  expect(screen.querySelector(".resident-review dd")?.textContent).toBe(pair.secondary.target.name);
  expect(screen.querySelector("details code")?.textContent).toBe(snapshotSha256);
  expect(screen.textContent).toContain("Reply received, comparison pending");
  expect(screen.textContent).not.toContain("returned code");
  expect(button("Advance")).toBeUndefined();
  expect(residents.can(residents.entries()[0], residents.entries()[0].page, { op: "act", id: 8 })).toBe(false);
  expect(compareButton()?.disabled).toBe(false);
  native.mockClear().mockResolvedValue(reply({ ...compareService, last: { ...last, comparison: "changed" } }));
  compareButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "compare", pin, token: last.token },
  });
  expect(screen.textContent).toContain("The selected file differed from the sent text.");
  expect(screen.textContent).not.toContain("returned code");
  expect(compareButton()).toBeUndefined();
  expect(button("Advance")?.disabled).toBe(false);
});

it("keeps the tab bound to the exact held receipt through cancellation, read failure and late clicks", async () => {
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const service = { ...compareService, last: held };
  const native = setup().mockResolvedValue(reply(service));
  const tab = mount(ResidentTab);
  await settle();
  expect(button("Hold")).toBeUndefined();
  for (const reason of ["document", "cancelled"]) {
    native.mockClear().mockRejectedValueOnce(reason);
    compareButton()!.click();
    await settle();
    expect(native.mock.calls.map(call => call[1])).toEqual([
      { request: { op: "compare", pin, token: held.token } }, { request: { op: "list" } },
    ]);
    expect(tab.querySelector("[role=alert]")?.textContent?.includes("file changed") ?? false).toBe(reason === "document");
    expect(compareButton()?.disabled).toBe(false);
  }
  native.mockClear().mockResolvedValue(reply({ ...service, last: { ...held, comparison: "matched" }, replyCode: 1 }));
  void residents.refresh();
  compareButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(compareButton()).toBeUndefined();
  expect(tab.textContent).toContain("The selected file matched the sent text. The extension received code 1.");
  expect(tab.querySelector("details code")?.textContent).toBe(snapshotSha256);
  native.mockResolvedValue(reply({ ...service, last: { ...held, comparison: "skipped" }, replyCode: 2 }));
  await residents.refresh();
  expect(tab.textContent).toContain("The recipient returned code 2. No comparison was needed.");
});

it("blocks comparisons when paused or revoked and never retries after an unknown result", async () => {
  vi.useFakeTimers();
  const service = { ...compareService, last: held };
  const native = setup().mockResolvedValue(reply(service));
  const screen = mount(ResidentScreen);
  await settle();
  for (const status of ["paused", "fault", "waiting"] as const) {
    native.mockResolvedValue(reply({ ...service, status, secondary: watch(1, status), enabled: status !== "fault" }));
    await residents.refresh();
    expect(!!compareButton()).toBe(status === "waiting");
    if (status === "fault") {
      expect(screen.textContent).toContain("Zerus received the reply without sharing it with the extension.");
      expect(screen.textContent).not.toContain("comparison pending");
    }
  }
  native.mockClear().mockRejectedValueOnce("unknown");
  compareButton()!.click();
  await settle();
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledTimes(1);
  expect(screen.querySelector("[role=alert]")?.textContent).toContain("The result is unknown");
  expect(compareButton()?.disabled).toBe(true);
});

it("saves only by receipt on the service page and scopes feedback to that installation and token", async () => {
  const native = setup().mockResolvedValue(reply(matched));
  const screen = mount(ResidentScreen);
  await settle();
  const updated = { ...matched, pin: { ...pin, revision: 3 } };
  native.mockClear().mockResolvedValue(reply(updated));
  const save = saveCopy()!;
  expect(save.closest(".resident-view")).toBeNull();
  save.click();
  save.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", exportRequest);
  expect(screen.querySelector(".resident-actions [role=status]")?.textContent).toBe("Copy saved.");
  for (const patch of [
    { last: { ...matched.last, token: uuid(7) } },
    { last: { ...matched.last, snapshotSha256: "cd".repeat(32) } },
    { pin: { ...pin, generation: uuid(8) } },
  ]) {
    native.mockResolvedValue(reply({ ...matched, ...patch }));
    await residents.refresh();
    expect(screen.textContent).not.toContain("Copy saved.");
    expect(saveCopy()?.disabled).toBe(false);
  }
});

it("keeps the matched receipt on the session tab after cancellation and file errors", async () => {
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const native = setup().mockResolvedValue(reply({ ...matched, secondary: watch(1, "offline") }));
  const tab = mount(ResidentTab);
  await settle();
  const save = saveCopy()!;
  save.focus();
  const current = residents.entries()[0];
  for (const [reason, warning] of [
    ["exists", "left it unchanged"], ["destination", "Choose another folder"],
    ["receipt", "sent text is unavailable"], ["cancelled", ""],
  ]) {
    native.mockClear().mockRejectedValueOnce(reason);
    save.click();
    await settle();
    expect(native.mock.calls.map(call => call[1])).toEqual(reason === "cancelled"
      ? [exportRequest, { request: { op: "list" } }] : [exportRequest]);
    const alert = tab.querySelector("[role=alert]");
    if (warning) expect(alert?.textContent).toContain(warning);
    else expect(alert).toBeNull();
    expect(residents.entries()[0]).toBe(current);
    expect(residents.issue()).toBeUndefined();
    expect(save.disabled).toBe(false);
    expect(document.activeElement).toBe(save);
  }
});

it("refuses export outside a current match, while another request is pending, or after a stale click", async () => {
  const native = setup().mockResolvedValue(reply(matched));
  mount(ResidentScreen);
  await settle();
  const old = residents.entries()[0];
  native.mockClear().mockResolvedValue(reply({ ...matched, pending: askSecond }));
  void residents.refresh();
  saveCopy()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(residents.can(old, old.page, { op: "export" })).toBe(false);
  for (const patch of [
    { ...matched, pending: askSecond }, { ...matched, pending: askSecond, admitted: true },
    { ...matched, status: "paused", secondary: watch(1, "paused") },
    { ...matched, status: "fault", secondary: watch(1, "fault"), enabled: false },
    { ...compareService, last: { ...sentFirst, snapshotSha256 }, replyCode: 1 },
    { ...compareService, last: held }, { ...compareService, last: { ...held, comparison: "waiting" } },
    { ...compareService, last: { ...held, comparison: "changed" } },
    { ...compareService, last: { ...held, comparison: "skipped" }, replyCode: 2 },
  ] as const) {
    native.mockResolvedValue(reply(patch));
    await residents.refresh();
    expect(residents.issue()).toBeUndefined();
    const current = residents.entries()[0];
    expect(residents.can(current, current.page, { op: "export" })).toBe(false);
    expect(saveCopy()).toBeUndefined();
  }
});

it("requires a fresh review after a stale or uncertain save and never repeats the write", async () => {
  vi.useFakeTimers();
  const native = setup().mockResolvedValue(reply(matched));
  const screen = mount(ResidentScreen);
  await settle();
  for (const reason of ["stale", "unknown", "unavailable", new Error("transport")]) {
    native.mockClear().mockRejectedValueOnce(reason);
    saveCopy()!.click();
    await settle();
    await vi.advanceTimersByTimeAsync(12000);
    expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", exportRequest);
    expect(screen.querySelector("[role=alert]")?.textContent).toContain(reason === "stale"
      ? "service changed" : "Check the folder and refresh before trying again");
    expect(saveCopy()?.disabled).toBe(true);
    await residents.refresh();
    expect(saveCopy()?.disabled).toBe(false);
  }
});

it("allows only a granted message snapshot and a digest on an accepted delivery", () => {
  const parse = (patch: object) => residentEntries({ entries: [{ ...item, ...patch }] })[0];
  const service = { snapshot: true, reply: true };
  const last = { ...sent, snapshotSha256 };
  expect(parse({ ...service, last, pending: ask })).toMatchObject({ ...service, last, pending: ask });
  for (const snapshot of [null, undefined, false, 1, "true", {}]) {
    expect(() => parse({ reply: true, snapshot })).toThrow();
  }
  for (const digest of [null, undefined, 0, "0".repeat(63), "A".repeat(64), "z".repeat(64), "a".repeat(65)]) {
    expect(() => parse({ ...service, last: { ...sent, snapshotSha256: digest } })).toThrow();
  }
  for (const invalid of [
    { snapshot: true }, { snapshot: true, reply: false }, { ...service, pending: launch },
    { ...service, pending: interruption }, { ...service, ...ready }, { last }, { reply: true, last },
    { ...service, snapshotSha256 }, { ...service, pending: { ...ask, snapshotSha256 } },
    { ...service, last: { ...last, outcome: "refused" } }, { ...service, last: { ...last, outcome: "unknown" } },
    { ...service, last: { ...last, text: "hidden" } }, { ...service, pending: { ...ask, path: "/example" } },
    { ...service, last: { ...launched, snapshotSha256 } }, { ...service, last: { ...interrupted, snapshotSha256 } },
  ]) expect(() => parse(invalid)).toThrow();
});

it("requests native selection with a pin and token, then offers the exact previous text digest", async () => {
  const service = { ...pair, snapshot: true } as const;
  const native = setup().mockResolvedValue(reply({ ...service, pending: askSecond }));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const tab = mount(ResidentTab);
  await settle();
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(pair.secondary.target.name);
  expect(tab.querySelector(".resident-review")?.textContent).toContain("one UTF-8 file up to 1,024 bytes");
  expect(snapshotButton()?.disabled).toBe(false);
  const last = { ...sent, token: ask.token, recipient: "secondary", snapshotSha256 } as const;
  const pending = { token: sent.token, text: ask.text.replace(ask.token, sent.token), recipient: "primary" } as const;
  native.mockClear().mockResolvedValue(reply({ ...service, last, pending, replyCode: 1 }));
  snapshotButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "snapshot", pin, token: ask.token },
  });
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(target.name);
  expect(tab.querySelector(".resident-card > p bdi")?.textContent).toBe(pair.secondary.target.name);
  expect(tab.querySelector("details code")?.textContent).toBe(snapshotSha256);
  expect(tab.querySelector(".resident-view")?.textContent).not.toContain(snapshotSha256);
  const copy = vi.spyOn(bridge, "copyText").mockResolvedValue();
  button("Copy SHA-256")!.click();
  await settle();
  expect(copy).toHaveBeenCalledExactlyOnceWith(snapshotSha256);
  expect(button("Copied")).toBeTruthy();
  copy.mockRejectedValueOnce(new Error());
  button("Copied")!.click();
  await settle();
  expect(tab.querySelector("[role=alert]")?.textContent).toContain("The clipboard is unavailable");
  native.mockClear();
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "approve", pin, token: pending.token },
  });
});

it("hides ungranted, stale and admitted file actions and blocks them for unavailable sessions", async () => {
  const native = setup().mockResolvedValue(reply({ ...pair, pending: askSecond }));
  mount(ResidentScreen);
  await settle();
  expect(snapshotButton()).toBeUndefined();
  expect(residents.can(residents.entries()[0], residents.entries()[0].page, { op: "snapshot" })).toBe(false);
  const service = { ...pair, snapshot: true, pending: askSecond } as const;
  for (const patch of [
    { status: "busy" }, { secondary: watch(1, "offline") }, { watch: [watch(2, "offline")] },
  ] satisfies Partial<Resident>[]) {
    native.mockResolvedValue(reply({ ...service, ...patch }));
    await residents.refresh();
    expect(snapshotButton()?.disabled).toBe(true);
  }
  native.mockResolvedValue(reply(service));
  await residents.refresh();
  native.mockClear().mockResolvedValue(reply({ ...service, admitted: true }));
  void residents.refresh();
  snapshotButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(snapshotButton()).toBeUndefined();
});

it("refreshes after a changed file or cancellation and never retries an uncertain send", async () => {
  vi.useFakeTimers();
  const service = { reply: true, snapshot: true, pending: ask } as const;
  const native = setup().mockResolvedValue(reply(service));
  const screen = mount(ResidentScreen);
  await settle();
  for (const reason of ["document", "cancelled"]) {
    native.mockClear().mockRejectedValueOnce(reason);
    snapshotButton()!.click();
    await settle();
    expect(native.mock.calls.map(call => call[1])).toEqual([
      { request: { op: "snapshot", pin, token: ask.token } }, { request: { op: "list" } },
    ]);
    expect(screen.querySelector("[role=alert]")?.textContent?.includes("file changed") ?? false).toBe(reason === "document");
    expect(snapshotButton()?.disabled).toBe(false);
  }
  native.mockClear().mockRejectedValueOnce("unknown");
  snapshotButton()!.click();
  await settle();
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledTimes(1);
  expect(screen.querySelector("[role=alert]")?.textContent).toContain("The result is unknown");
  expect(snapshotButton()?.disabled).toBe(true);
});

it("requires both recipients ready and every observer online, including on a late click", async () => {
  const service = { ...pair, pending: askSecond };
  const native = setup().mockResolvedValue(reply(service));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.querySelectorAll(".resident-watch")).toHaveLength(1);
  expect(button("Review and send…")?.disabled).toBe(false);
  native.mockClear().mockResolvedValue(reply({ ...pair, pending: { ...ask, recipient: "primary" }, pin: { ...pin, revision: 2 } }));
  void residents.refresh();
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(screen.querySelector(".resident-review dd")?.textContent).toBe(target.name);
  for (const patch of [
    { status: "offline" }, { status: "busy" }, { secondary: watch(1, "offline") }, { secondary: watch(1, "busy") },
    { watch: [watch(2, "offline")] },
  ] as const) {
    native.mockResolvedValue({ entries: [{ ...item, ...service, ...patch }] });
    await residents.refresh();
    expect(button("Review and send…")?.disabled).toBe(true);
    expect(button("Reject")?.disabled).toBe(false);
    expect(button("Revoke access…")?.disabled).toBe(false);
    expect(screen.querySelector(".resident-review")?.textContent).toContain("watch" in patch
      ? "Sending is unavailable while an observed session is offline."
      : "Sending is available when both sessions are ready.");
  }
});

it("uses the last recipient's status for replies and names both directions in Russian", async () => {
  const catalog = (await import("../i18n.ru.json")).default;
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(catalog, "ru", source, ...args));
  const service = { ...pair, last: { ...sent, recipient: "secondary" } } as const;
  const native = setup().mockResolvedValue(reply({ ...service, status: "offline", secondary: watch(1, "busy") }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).toContain("Возможные получатели");
  expect(screen.textContent).toContain("Вторая сессия");
  expect(screen.textContent).toContain("Ждём ответа от получателя.");
  expect(screen.querySelector(".resident-card > p bdi")?.textContent).toBe(pair.secondary.target.name);
  native.mockResolvedValue(reply({ ...service, secondary: watch(1, "offline") }));
  await residents.refresh();
  expect(screen.textContent).not.toContain("Ждём ответа от получателя.");
  native.mockResolvedValue(reply({ ...service, replyCode: 42, pending: { ...ask, recipient: "primary" } }));
  await residents.refresh();
  expect(screen.querySelector(".resident-card > p")?.textContent).toContain("Последний получатель");
  expect(screen.querySelector(".resident-card > p bdi")?.textContent).toBe(pair.secondary.target.name);
  expect(screen.querySelector(".resident-card > p")?.textContent).toContain("код 42");
  expect(screen.querySelector(".resident-review dd")?.textContent).toBe(target.name);
});

it("requires exact, distinct secondary scope and per-message recipients only for dual services", () => {
  const parse = (patch: object) => residentEntries({ entries: [{ ...item, ...patch }] })[0];
  for (const invalid of [
    { secondary: pair.secondary }, { ...pair, reply: false }, { ...pair, watch: [] },
    { ...pair, watch: [watch(2), watch(3), watch(4)] }, { ...pair, recipient: "primary" },
    { ...pair, last: sent }, { ...pair, pending: ask }, { ...pair, pending: askSecond, last: sent },
    { ...pair, pending: ask, last: sentFirst }, { ...pair, pending: launch }, { ...pair, last: interrupted },
    { ...pair, pending: { ...askSecond, start } }, { ...pair, ...ready }, { ...pair, worktree },
    { ...pair, target: { ...target, name: "claude/example/one" } },
    { pending: askSecond }, { last: sentFirst }, { reply: true, pending: askSecond }, { reply: true, last: sentFirst },
    { pending: { ...ask, recipient: undefined } }, { last: { ...sent, recipient: null } },
  ]) expect(() => parse(invalid)).toThrow();
  for (const recipient of [null, undefined, "watch", "Primary", 1, true, {}]) {
    expect(() => parse({ ...pair, pending: { ...ask, recipient } })).toThrow();
    expect(() => parse({ ...pair, last: { ...sent, recipient } })).toThrow();
  }
  for (const secondary of [
    null, undefined, [], {}, watch(1, "waiting"), { ...watch(1), recipient: "secondary" },
    { ...watch(1), target: { ...watch(1).target, name: "claude/example/two" } },
    { ...watch(1), target: { ...watch(1).target, computer: "remote" } },
  ]) expect(() => parse({ reply: true, secondary })).toThrow();
  for (const key of ["name", "sessionId", "runId", "conversationId"] as const) {
    const shared = { [key]: pair.secondary.target[key] };
    expect(() => parse({ ...pair, target: { ...target, ...shared } })).toThrow();
    expect(() => parse({ ...pair, watch: [{ ...watch(2), target: { ...watch(2).target, ...shared } }] })).toThrow();
  }
});

it("keeps status-only sessions on the primary tab and sends no renderer-selected identities", async () => {
  const rows = [watch(2, "busy"), watch(1), watch(3)];
  const native = setup().mockResolvedValue(reply({ watch: rows, pending: proposal }));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const tab = mount(ResidentTab);
  await settle();
  const visible = (s: Session) => workspaceTabs.find(t => t.id === "resident")!.entry(s).show;
  expect(visible(row)).toBe(true);
  for (const extra of rows) expect(visible({ ...row, ...extra.target })).toBe(false);
  expect(tab.querySelector("header + .resident-watch")?.textContent).toContain("Status only");
  expect([...tab.querySelectorAll(".resident-watch dt")].map(dt => dt.textContent)).toEqual(rows.map(r => r.target.name));
  expect([...tab.querySelectorAll(".resident-watch dd")].map(dd => dd.textContent)).toEqual(["Session busy", "Ready", "Ready"]);
  expect(tab.querySelector(".resident-review dt")?.textContent).toBe("Recipient");
  expect(tab.querySelector(".resident-review dd")?.textContent).toBe(target.name);
  expect(button("Review and send…")?.disabled).toBe(false);
  native.mockClear();
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "approve", pin, token: proposal.token },
  });
});

it("blocks stale and offline sends while preserving rejection and revocation", async () => {
  const native = setup().mockResolvedValue(reply({ watch: [watch(1)], pending: proposal }));
  const screen = mount(ResidentScreen);
  await settle();
  const old = residents.entries()[0];
  native.mockClear().mockResolvedValue(reply({ watch: [watch(1, "offline")], pending: proposal }));
  void residents.refresh();
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(residents.can(old, old.page, { op: "approve" })).toBe(false);
  expect(screen.textContent).toContain("Sending is unavailable while an observed session is offline.");
  expect(button("Review and send…")?.disabled).toBe(true);
  expect(button("Reject")?.disabled).toBe(false);
  expect(button("Revoke access…")?.disabled).toBe(false);
  for (const status of ["paused", "waiting", "fault"] as const) {
    native.mockResolvedValue(reply({ status, watch: [watch(1, status)], pending: proposal }));
    await residents.refresh();
    const current = residents.entries()[0];
    expect(residents.can(current, current.page, { op: "approve" })).toBe(false);
    expect(residents.can(current, current.page, { op: "revoke" })).toBe(true);
  }
});

it("distinguishes the recipient from read-only observations in Russian", async () => {
  const catalog = (await import("../i18n.ru.json")).default;
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(catalog, "ru", source, ...args));
  setup().mockResolvedValue(reply({ watch: [watch(2, "busy")], pending: proposal }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).toContain("Основная сессия");
  expect(screen.querySelector(".resident-watch")?.textContent).toContain("Только просмотр статуса");
  expect(screen.querySelector(".resident-watch dd")?.textContent).toBe("Сессия занята");
  expect(screen.querySelector(".resident-review dt")?.textContent).toBe("Получатель");
  expect(screen.querySelector(".resident-review dd")?.textContent).toBe(target.name);
});

it("rejects malformed, ambiguous or mixed status observations as a whole", () => {
  const first = watch(1);
  const second = watch(2);
  const check = (watch: unknown, patch: object = {}) => residentEntries({ entries: [{ ...item, watch, ...patch }] });
  for (const invalid of [
    null, undefined, [], [first, second, watch(3), watch(4)], [[first.target, "idle"]],
    [{ ...first, target: Object.values(first.target) }], [{ ...first, session: true }],
    [{ ...first, target: { ...first.target, computer: "remote" } }],
    [{ ...first, target: { ...first.target, name: "claude/project/one" } }],
    [watch(1, "waiting")], [watch(1, "paused")], [watch(1, "fault")], [{ ...first, status: "lost" }],
  ]) expect(() => check(invalid)).toThrow();
  for (const key of ["name", "sessionId", "runId", "conversationId"] as const) {
    for (const other of [target, first.target]) {
      expect(() => check([first, { ...second, target: { ...second.target, [key]: other[key] } }])).toThrow();
    }
  }
  for (const patch of [
    { status: "waiting" }, { status: "paused" }, { status: "fault" },
    { target: { ...target, name: "claude/project/one" } },
    { pending: interruption }, { pending: separate }, { pending: launch },
    { last: launched }, { last: interrupted }, ready, active, { worktree },
  ]) expect(() => check([first], patch)).toThrow();
});

it("discovers once, avoids empty rail entries and polls only an open, visible surface with enabled services", async () => {
  vi.useFakeTimers();
  const native = setup().mockResolvedValueOnce({ entries: [] });
  const [hidden, hide] = createSignal(false);
  vi.spyOn(visibility, "pageHidden").mockImplementation(hidden);
  cleanup.push(createRoot(dispose => { residentWorkspace.mount(); return dispose; }));
  const rail = mount(Rail);
  const entry = () => rail.querySelector<HTMLButtonElement>('[aria-label="Services"]');
  await settle();
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(entry()).toBeNull();
  window.dispatchEvent(new Event("focus"));
  await settle();
  window.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledTimes(2);
  entry()!.click();
  expect(ui.page()).toBe("services");
  expect(workspacePages.find(p => p.id === "services")?.visible?.()).toBe(true);
  mount(ResidentScreen);
  await settle();
  const original = button("Advance");
  await vi.advanceTimersByTimeAsync(3100);
  expect(native).toHaveBeenCalledTimes(4);
  expect(button("Advance")).toBe(original);
  hide(true);
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledTimes(4);
  setExtensionsPaused(true);
  hide(false);
  expect(ui.page()).toBe("sessions");
  expect(entry()).toBeNull();
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledTimes(4);
});

it("opens local services from the manager before the first installation", async () => {
  const native = setup().mockResolvedValue({ entries: [] });
  ui.setPage("settings");
  const manager = mount(ExtensionsSection);
  manager.querySelector<HTMLButtonElement>(".extension-more")!.click();
  manager.querySelector<HTMLButtonElement>('[role=option][data-value="services"]')!.click();
  expect(ui.page()).toBe("services");
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).toContain("No services installed");
  native.mockResolvedValue(reply());
  button("Refresh")!.click();
  await settle();
  expect(screen.querySelector("article")?.textContent).toContain("Steps");
});

it("requires the exact local session and run, including at the point of an action", async () => {
  const native = setup();
  const [selected, select] = createSignal(row);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  await residents.refresh();
  const visible = (s?: Session) => workspaceTabs.find(t => t.id === "resident")!.entry(s).show;
  expect(visible(row)).toBe(true);
  for (const patch of [
    { computer: "remote" }, { sessionId: uuid(6) }, { runId: uuid(6) }, { conversationId: uuid(6) },
    { name: "codex/example/two" }, { runId: undefined }, { archiveId: "old" }, { state: "archived" },
  ]) expect(visible({ ...row, ...patch })).toBe(false);
  ui.setSubagentOpen("child");
  expect(visible(row)).toBe(false);
  ui.setSubagentOpen(undefined);
  const tab = mount(ResidentTab);
  await settle();
  const hold = button("Hold")!;
  expect(button("Advance")).toBeUndefined();
  hold.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "act", pin, id: 9 } });
  native.mockClear();
  void residents.refresh();
  hold.click();
  select({ ...row, runId: uuid(6) });
  await settle();
  expect(tab.querySelector("article")).toBeNull();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
});

it("renders plain data, keeps native review separate and sends only the selected pin and token", async () => {
  const native = setup().mockResolvedValueOnce(reply({ status: "busy" }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.querySelector("dd")?.textContent).toBe("<img src=x>");
  const advance = button("Advance")!;
  native.mockResolvedValue(reply({ pending: proposal, pin: { ...pin, revision: 2 } }));
  advance.click();
  advance.click();
  await settle();
  expect(native).toHaveBeenCalledTimes(2);
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "act", pin, id: 8 } });
  expect(advance.isConnected).toBe(false);
  expect(screen.querySelector("aside")?.textContent).toContain(proposal.text);
  expect(screen.querySelector("img, a")).toBeNull();
  expect(screen.textContent).not.toContain(proposal.token);
  native.mockClear().mockRejectedValueOnce("cancelled");
  button("Review and send…")!.click();
  await settle();
  expect(native).toHaveBeenNthCalledWith(1, "extension_resident", {
    request: { op: "approve", pin: { ...pin, revision: 2 }, token: proposal.token },
  });
  expect(native).toHaveBeenNthCalledWith(2, "extension_resident", { request: { op: "list" } });
  expect(button("Review and send…")?.disabled).toBe(false);
  expect(screen.querySelector("[role=alert]")).toBeNull();
});

it("blocks stale, admitted, disabled and uncertain actions while preserving native revocation", async () => {
  const native = setup().mockResolvedValue(reply({ status: "offline", pending: proposal }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(button("Review and send…")?.disabled).toBe(true);
  native.mockRejectedValueOnce("stale");
  button("Reject")!.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "reject", pin } });
  expect(screen.querySelector("[role=alert]")).toBeTruthy();
  expect(screen.querySelector(".resident-status")?.textContent).toBe("Status unknown");
  expect(button("Reject")?.disabled).toBe(true);
  native.mockResolvedValue(reply({ pending: proposal, admitted: true }));
  await residents.refresh();
  expect(screen.textContent).toContain("Awaiting receipt");
  expect(button("Review and send…")).toBeUndefined();
  expect(button("Reject")).toBeUndefined();
  native.mockResolvedValue(reply({ last: { token: proposal.token, outcome: "unknown" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("Delivery unknown");
  expect(button("Advance")).toBeUndefined();
  native.mockResolvedValue(reply({ enabled: false, status: "fault" }));
  button("Revoke access…")!.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "revoke", pin } });
  expect(screen.textContent).toContain("Last saved view");
  expect(screen.querySelector("article button")).toBeNull();
});

it("reviews exactly one busy turn and submits only an interrupt pin and token, even on double click", async () => {
  const native = setup().mockResolvedValue(reply({ status: "busy", pending: interruption }));
  const screen = mount(ResidentScreen);
  await settle();
  const review = screen.querySelector("aside")!;
  expect(review.textContent).toContain("Interrupt this turn?");
  expect(review.textContent).toContain(target.name);
  expect(review.textContent).toContain(interruption.text);
  expect(review.querySelector("job")).toBeNull();
  expect(review.textContent).toContain(":20.1234567");
  expect(review.textContent).not.toContain(interruption.interrupt);
  expect(review.textContent).toContain("This reason will not be sent to Codex.");
  expect(review.textContent).toContain("The session stays open. Background work may continue.");
  expect(button("Review and send…")).toBeUndefined();
  expect(button("Review and start…")).toBeUndefined();
  const busy = residents.entries()[0];
  expect(residents.can(busy, busy.page, { op: "approve" })).toBe(false);
  expect(residents.can(busy, busy.page, { op: "start" })).toBe(false);
  native.mockClear().mockResolvedValue(reply({ status: "busy", pending: interruption, admitted: true }));
  const confirm = button("Review and interrupt…")!;
  confirm.click();
  confirm.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "interrupt", pin, token: interruption.token },
  });
  expect(screen.textContent).toContain("Awaiting receipt");
  expect(button("Review and interrupt…")).toBeUndefined();
  expect(button("Reject")).toBeUndefined();
  native.mockResolvedValue(reply({ status: "busy", last: interrupted }));
  await residents.refresh();
  expect(screen.textContent).toContain("Interrupt requested. Check the session to see whether the turn ended.");
  expect(screen.textContent).toContain(":20.1234567");
  expect(screen.textContent).not.toContain("message");
  native.mockResolvedValue(reply({ last: { ...interrupted, outcome: "refused" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("Interrupt not sent.");
});

it("discards a stale interrupt on the session tab and never treats it as an idle send", async () => {
  const native = setup().mockResolvedValue(reply({ status: "busy", pending: interruption }));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  mount(ResidentTab);
  await settle();
  const old = residents.entries()[0];
  const next = { ...interruption, interrupt: "1793000000.5", token: uuid(6) };
  native.mockClear().mockResolvedValue(reply({ status: "busy", pending: next, pin: { ...pin, revision: 2 } }));
  void residents.refresh();
  button("Review and interrupt…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  expect(residents.can(old, old.tab, { op: "interrupt" })).toBe(false);
  expect(document.body.textContent).toContain(":20.5");
  expect(document.body.textContent).not.toContain(":20.1234567");
  expect(button("Review and interrupt…")?.disabled).toBe(false);
  native.mockResolvedValue(reply({ pending: next }));
  await residents.refresh();
  const idle = residents.entries()[0];
  expect(residents.can(idle, idle.tab, { op: "approve" })).toBe(false);
  expect(residents.can(idle, idle.tab, { op: "interrupt" })).toBe(false);
  expect(button("Review and interrupt…")?.disabled).toBe(true);
  expect(button("Review and send…")).toBeUndefined();
  expect(button("Reject")?.disabled).toBe(false);
});

it("explains turn scope and uncertain submission in Russian without retrying", async () => {
  const catalog = (await import("../i18n.ru.json")).default;
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(catalog, "ru", source, ...args));
  vi.spyOn(i18n, "uiLanguage").mockReturnValue("ru");
  const native = setup().mockResolvedValue(reply({ status: "busy", pending: interruption }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(screen.textContent).toContain("Прервать этот ход?");
  expect(screen.textContent).toContain("Сессия останется открытой.");
  expect(screen.textContent).toContain("Zerus не отправит этот текст в Codex.");
  native.mockClear().mockResolvedValue(reply({ last: { ...interrupted, outcome: "unknown" } }));
  button("Проверить и прервать…")!.click();
  await settle();
  await residents.refresh();
  expect(native.mock.calls).toEqual([
    ["extension_resident", { request: { op: "interrupt", pin, token: interruption.token } }],
    ["extension_resident", { request: { op: "list" } }],
  ]);
  expect(screen.textContent).toContain("Неизвестно, дошёл ли запрос на прерывание. Zerus не будет повторять попытку.");
  expect(button("Advance")).toBeUndefined();
  native.mockResolvedValue(reply({ last: { ...interrupted, outcome: "refused" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("Запрос на прерывание не отправлен.");
});

it("rejects malformed or mixed interrupts and never extends a follow grant", () => {
  const other = { ...target, name: "claude/example/one" };
  for (const patch of [
    { pending: { ...interruption, start } }, { last: { ...interrupted, start: true } },
    { pending: { ...interruption, extra: true } }, { last: { ...interrupted, session: created.name } },
    { last: { ...interrupted, worktree } }, { last: { ...interrupted, extra: true } },
    { target: other, pending: interruption }, { target: other, last: interrupted },
    { ...switched, pending: { ...interruption, token: message.token } },
    { ...settled, last: { ...interrupted, token: message.token } },
    ...[undefined, null, {}, [], 1, "", "0", "0.0", "1.0", "1.50", "-1", "01", "1e9", "253402300800",
      "0.0000000001", "1\n"].flatMap(interrupt => [
      { pending: { ...interruption, interrupt } }, { last: { ...interrupted, interrupt } },
    ]),
  ]) expect(() => residentEntries({ entries: [{ ...item, ...patch }] })).toThrow();
});

it("reviews a separate empty Codex session and never sends its purpose, folder or account", async () => {
  const pending = { ...launch, start: { ...start, directory: { inode: 12345 } } };
  const native = setup().mockResolvedValue(reply({ pending }));
  const screen = mount(ResidentScreen);
  await settle();
  const review = screen.querySelector("aside")!;
  expect(review.textContent).toContain("Start a new Codex session");
  expect(review.textContent).toContain("empty local session with default settings");
  expect(review.textContent).toContain("will not be sent");
  expect(review.textContent).toContain("Both sessions can change the same files");
  expect(review.textContent).toContain("does not grant the extension access");
  expect([...review.querySelectorAll("dd")].map(d => d.textContent))
    .toEqual([launch.text, target.name, start.account, start.folder, start.tag]);
  expect(review.querySelector("img, a")).toBeNull();
  expect(button("Review and send…")).toBeUndefined();
  const entry = residents.entries()[0];
  expect(entry.pending).toEqual(launch);
  expect(residents.can(entry, entry.page, { op: "approve" })).toBe(false);
  native.mockClear().mockRejectedValueOnce("cancelled");
  const open = button("Review and start…")!;
  open.click();
  open.click();
  await settle();
  const request = { op: "start", pin, token: launch.token };
  expect(native.mock.calls).toEqual([
    ["extension_resident", { request }], ["extension_resident", { request: { op: "list" } }],
  ]);
  expect(button("Review and start…")?.disabled).toBe(false);
  expect(screen.querySelector("[role=alert]")).toBeNull();

  const session = `codex/example/${start.tag}`;
  native.mockClear().mockResolvedValue(reply({ last: { token: launch.token, outcome: "accepted", start: true, session } }));
  button("Review and start…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request });
  expect(screen.textContent).toContain("Codex session started.");
  expect(screen.textContent).toContain(session);
  expect(screen.textContent).not.toContain("delivery");
  expect(screen.querySelector("aside")).toBeNull();
});

it("reviews a generated worktree before starting, keeping the native path and commit out of IPC requests", async () => {
  const native = setup().mockResolvedValue(reply({ pending: separate }));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  const tab = mount(ResidentTab);
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  const review = tab.querySelector("aside")!;
  expect(review.textContent).toContain("Start Codex in a new worktree");
  expect(review.textContent).toContain("Uncommitted changes stay in the source folder");
  expect(review.textContent).toContain("does not grant the extension access");
  expect(review.textContent).toContain("Git may run checkout hooks and filters");
  expect(review.textContent).toContain("folder and branch may remain");
  expect(review.textContent).not.toContain("Both sessions can change the same files");
  expect(review.querySelector("a, img")).toBeNull();
  expect([...review.querySelectorAll("dd")].map(d => d.textContent))
    .toEqual([launch.text, target.name, start.account, start.folder, plan.folder, plan.branch, plan.base, start.tag]);
  expect(button("Review and send…")).toBeUndefined();
  const submit = button("Review and start…")!;
  native.mockClear().mockResolvedValue(reply({ last: { ...launched, worktree } }));
  submit.click();
  submit.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "start", pin, token: launch.token },
  });
  expect(tab.querySelector("aside")).toBeNull();
  expect(tab.textContent).toContain("Codex session started.");
  expect(tab.textContent).toContain("Revoking access keeps the worktree and branch");
  expect(tab.textContent).toContain(worktree.folder);
  expect(tab.textContent).not.toContain(plan.base);
});

it("keeps the worktree visible during review of a follow, after an uncertain launch and on revocation", async () => {
  const native = setup().mockResolvedValue(reply({ ...ready, last: { ...launched, worktree } }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(switchButton()?.disabled).toBe(false);
  expect(screen.querySelector(".resident-worktree")?.textContent).toContain(worktree.folder);
  native.mockResolvedValue(reply({ pending: separate, admitted: true }));
  await residents.refresh();
  expect(screen.textContent).toContain("Checking launch status");
  expect(screen.textContent).toContain(plan.folder);
  expect(button("Review and start…")).toBeUndefined();
  const last = { start: true, token: launch.token, outcome: "unknown", worktree } as const;
  native.mockResolvedValue(reply({ last }));
  await residents.refresh();
  expect(screen.textContent).toContain("could not confirm the launch");
  expect(screen.textContent).toContain("folder and branch may still exist");
  expect(screen.textContent).toContain("Worktree location");
  expect(screen.textContent).not.toContain("New worktree");
  expect([...screen.querySelectorAll(".resident-worktree dd")].map(d => d.textContent))
    .toEqual([worktree.folder, worktree.branch]);
  expect(button("Advance")).toBeUndefined();
  expect(button("Review and start…")).toBeUndefined();
  native.mockClear().mockResolvedValue(reply({ last, enabled: false, status: "fault" }));
  button("Revoke access…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "revoke", pin } });
  expect(screen.textContent).toContain(worktree.folder);
  expect(screen.querySelector("article button")).toBeNull();
});

it("requires a token-bound worktree, canonical paths and a full commit without falling back to a shared folder", () => {
  const entry = (tree: unknown) => ({ entries: [{ ...item, pending: { ...launch, start: { ...start, worktree: tree } } }] });
  const longer = { ...plan, base: "ab".repeat(32) };
  expect(residentEntries(entry(longer))[0].pending?.start?.worktree).toEqual(longer);
  for (const invalid of [
    null, undefined, true, [], {}, worktree,
    ...["main", "cd".repeat(19), "A".repeat(40), "0".repeat(40), "0".repeat(64), "f".repeat(41), "a".repeat(65), "c".repeat(40) + "\n"]
      .map(base => ({ ...plan, base })),
    ...[start.folder, "/another/project-work-12345675", "/example/../project-work-12345675", plan.folder + "/"]
      .map(folder => ({ ...plan, folder })),
    { ...plan, branch: "work-12345676" },
  ]) expect(() => residentEntries(entry(invalid))).toThrow();
  for (const patch of [
    { worktree: null }, { worktree: {} }, { start: undefined }, { token: uuid(6) },
    { worktree: { ...worktree, folder: "/-work-12345675" } },
    { worktree: { ...worktree, folder: "/../example-work-12345675" } },
    { worktree: { ...worktree, branch: "main" } },
  ]) expect(() => residentEntries({ entries: [{ ...item, last: { ...launched, worktree, ...patch } }] })).toThrow();
  for (const patch of [{}, { start: true }, { start: true, outcome: "refused" }])
    expect(() => residentEntries({ entries: [{ ...item, last: { token: launch.token, outcome: "accepted", worktree, ...patch } }] })).toThrow();
});

it("separates declined, pending and unknown launches from message delivery", async () => {
  const native = setup().mockResolvedValue(reply({ pending: launch, status: "busy" }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(button("Review and start…")?.disabled).toBe(true);
  expect(screen.textContent).toContain("when the current session is ready");
  const receipt = { token: launch.token, start: true } as const;
  native.mockResolvedValue(reply({ last: { ...receipt, outcome: "refused" } }));
  button("Reject")!.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "reject", pin } });
  expect(screen.textContent).toContain("Session launch declined.");
  expect(screen.textContent).not.toContain("Last message");
  native.mockResolvedValue(reply({ last: { ...receipt, outcome: "accepted" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("Launch accepted.");
  native.mockResolvedValue(reply({ pending: launch, admitted: true }));
  await residents.refresh();
  expect(screen.textContent).toContain("Checking launch status…");
  expect(button("Review and start…")).toBeUndefined();
  expect(button("Reject")).toBeUndefined();
  native.mockResolvedValue(reply({ last: { ...receipt, outcome: "unknown" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("could not confirm the launch");
  expect(screen.textContent).not.toContain("Delivery unknown");
  expect(button("Advance")).toBeUndefined();
  expect(button("Revoke access…")?.disabled).toBe(false);
});

it("never retries a launch after losing the native reply", async () => {
  vi.useFakeTimers();
  const native = setup().mockResolvedValue(reply({ pending: launch }));
  const screen = mount(ResidentScreen);
  await settle();
  native.mockClear().mockRejectedValueOnce("unknown");
  button("Review and start…")!.click();
  await settle();
  expect(screen.querySelector("[role=alert]")?.textContent).toContain("The result is unknown");
  expect(button("Review and start…")?.disabled).toBe(true);
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "start", pin, token: launch.token },
  });
  native.mockResolvedValue(reply({ last: { token: launch.token, outcome: "unknown", start: true } }));
  button("Refresh")!.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "list" } });
  expect(button("Review and start…")).toBeUndefined();
  expect(screen.textContent).toContain("could not confirm the launch");
});

it("abandons stale launch clicks on the session tab even if a send replaces the proposal", async () => {
  const native = setup().mockResolvedValue(reply({ pending: launch }));
  vi.spyOn(ui, "selected").mockReturnValue(row);
  mount(ResidentTab);
  await settle();
  const original = residents.entries()[0];
  native.mockClear().mockResolvedValue(reply({ pin: { ...pin, revision: 2 }, pending: proposal }));
  void residents.refresh();
  button("Review and start…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  const current = residents.entries()[0];
  expect(residents.can(original, original.tab, { op: "start" })).toBe(false);
  expect(residents.can(current, current.tab, { op: "start" })).toBe(false);
  expect(button("Review and send…")?.disabled).toBe(false);
});

it("refuses malformed launches instead of treating them as messages", () => {
  const other = { ...target, name: "claude/example/one" };
  expect(() => residentEntries(reply({ target: other, pending: launch }))).toThrow();
  expect(residentEntries(reply({ target: other, pending: proposal }))[0].pending).toEqual(proposal);
  for (const invalid of [
    null, undefined, true, [], {}, { ...start, tag: `service-${uuid(6)}` }, { ...start, tag: start.tag.toUpperCase() },
    { ...start, folder: "relative" }, { ...start, folder: "/example/../other" }, { ...start, folder: "/x\u202e" },
    { ...start, folder: "/" + "я".repeat(512) }, { ...start, account: "" }, { ...start, account: "-default" },
    { ...start, account: "x".repeat(129) }, { ...start, account: "line\nbreak" },
  ]) expect(() => residentEntries({ entries: [{ ...item, pending: { ...launch, start: invalid } }] })).toThrow();
  for (const patch of [
    { start: false }, { start: null }, { session: "codex/example/missing-kind" },
    { start: true, session: "" }, { start: true, session: "claude/example/other" },
    { start: true, session: "codex/example/.." }, { start: true, session: "codex/\u202ex" },
    { start: true, session: "codex/example/other", outcome: "unknown" },
    { start: true, session: "codex/example/other", outcome: "refused" },
  ]) expect(() => residentEntries({ entries: [{
    ...item, last: { token: launch.token, outcome: "accepted", ...patch },
  }] })).toThrow();
});

it("offers a separate review only for a host-confirmed conversation on a running service", async () => {
  const native = setup().mockResolvedValue(reply({ last: launched }));
  const screen = mount(ResidentScreen);
  await settle();
  expect(switchButton()).toBeUndefined();
  native.mockResolvedValue(reply({ last: launched, follow: { state: "waiting" } }));
  await residents.refresh();
  expect(screen.textContent).toContain("Waiting for the new Codex session to start a conversation");
  expect(screen.textContent).toContain(created.name);
  expect(switchButton()).toBeUndefined();
  for (const status of ["paused", "fault", "waiting", "idle", "busy", "offline"] as const) {
    native.mockResolvedValue(reply({ ...ready, status }));
    await residents.refresh();
    const entry = residents.entries()[0];
    const allowed = ["idle", "busy", "offline"].includes(status);
    expect(residents.can(entry, entry.page, { op: "follow" })).toBe(allowed);
    expect(switchButton()?.disabled === false).toBe(allowed);
  }
  const review = screen.querySelector("aside")!;
  expect([...review.querySelectorAll("dd")].map(d => d.textContent)).toEqual([target.name, created.name]);
  expect(review.textContent).toContain("cannot send messages, control sessions or start more sessions");
  expect(review.textContent).toContain("Neither session will be stopped. This change cannot be undone.");
  expect(review.querySelectorAll("button")).toHaveLength(1);
  native.mockClear().mockRejectedValueOnce("cancelled");
  switchButton()!.click();
  await settle();
  expect(native.mock.calls).toEqual([
    ["extension_resident", { request: { op: "follow", pin, token: launched.token } }],
    ["extension_resident", { request: { op: "list" } }],
  ]);
  expect(switchButton()?.disabled).toBe(false);
  expect(screen.querySelector("[role=alert]")).toBeNull();
});

it("moves the tab to the exact new run once and keeps only private service actions and revocation", async () => {
  const native = setup().mockResolvedValue(reply({ ...ready, status: "busy" }));
  const [selected, select] = createSignal(row);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  const tab = mount(ResidentTab);
  await settle();
  const visible = (s: Session) => workspaceTabs.find(t => t.id === "resident")!.entry(s).show;
  const next = { ...row, ...created };
  expect(visible(row)).toBe(true);
  expect(visible(next)).toBe(false);
  const original = residents.entries()[0];
  native.mockClear().mockResolvedValue(reply({ ...active, status: "waiting" }));
  const buttonBefore = switchButton()!;
  buttonBefore.click();
  buttonBefore.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "follow", pin, token: launched.token } });
  expect(residents.can(original, original.tab, { op: "follow" })).toBe(false);
  expect(visible(row)).toBe(false);
  expect(tab.querySelector("article")).toBeNull();
  expect(visible(next)).toBe(true);
  expect(visible({ ...next, runId: row.runId })).toBe(false);
  expect(visible({ ...next, conversationId: row.conversationId })).toBe(false);
  select(next);
  expect(tab.textContent).toContain("Read-only access to session status");
  expect(tab.textContent).toContain("Last saved view");
  expect(button("Hold")).toBeUndefined();
  const waiting = residents.entries()[0];
  expect(residents.can(waiting, waiting.tab, { op: "act", id: 9 })).toBe(false);
  native.mockResolvedValue(reply(active));
  await residents.refresh();
  expect(button("Hold")?.disabled).toBe(false);
  expect(switchButton()).toBeUndefined();
  const current = residents.entries()[0];
  for (const op of ["start", "approve", "reject", "follow"] as const)
    expect(residents.can(current, current.tab, { op })).toBe(false);
  mount(ResidentScreen);
  await settle();
  expect(button("Revoke access…")?.disabled).toBe(false);
  native.mockResolvedValue(reply({ ...active, status: "fault" }));
  await residents.refresh();
  expect(button("Hold")).toBeUndefined();
  expect(button("Revoke access…")?.disabled).toBe(false);
  expect(tab.textContent).toContain("Service stopped");
});

it("reviews a one-message switch and then the exact proposal separately", async () => {
  const native = setup().mockResolvedValue(reply(messageReady));
  const screen = mount(ResidentScreen);
  await settle();
  const review = screen.querySelector("aside")!;
  expect(review.textContent).toContain("propose one message");
  expect(review.textContent).toContain("requires your separate approval");
  expect(review.textContent).toContain("cannot start more sessions");
  expect(review.textContent).not.toContain("cannot send messages");
  native.mockClear().mockResolvedValue(reply(switched));
  switchButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "follow", pin, token: launched.token } });
  expect(screen.textContent).toContain("propose one message for your approval");
  expect(screen.textContent).not.toContain("Read-only access");
  expect(button("Review and send…")).toBeUndefined();
  native.mockResolvedValue(reply({ ...switched, pending: message, status: "busy" }));
  await residents.refresh();
  expect(button("Review and send…")?.disabled).toBe(true);
  native.mockResolvedValue(reply({ ...switched, pending: message }));
  await residents.refresh();
  const proposal = screen.querySelector("aside")!;
  expect(proposal.textContent).toContain(message.text);
  expect(proposal.textContent).toContain(created.name);
  expect(proposal.textContent).toContain("After you send or reject");
  expect(proposal.querySelector("patch")).toBeNull();
  expect(button("Review and start…")).toBeUndefined();
  expect(switchButton()).toBeUndefined();
  native.mockClear().mockResolvedValue(reply({ ...switched, pending: message, admitted: true }));
  const send = button("Review and send…")!;
  send.click();
  send.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "approve", pin: switched.pin, token: message.token },
  });
  expect(screen.textContent).toContain("Awaiting receipt");
  expect(button("Reject")).toBeUndefined();
  for (const [outcome, text] of [
    ["accepted", "Last message accepted"], ["refused", "Last message declined"], ["unknown", "Delivery unknown"],
  ] as const) {
    native.mockResolvedValue(reply({ ...settled, last: { ...settled.last, outcome } }));
    await residents.refresh();
    expect(screen.textContent).toContain(text);
    expect(screen.textContent).toContain("Read-only access");
    expect(screen.textContent).toContain(worktree.folder);
    expect(screen.textContent).not.toContain("may still exist");
    expect(button("Review and send…")).toBeUndefined();
    expect(button("Revoke access…")?.disabled).toBe(false);
  }
});

it("keeps the worktree and delivery status as history when access ends during submission", async () => {
  const native = setup().mockResolvedValue(reply({ ...switched, pending: message, admitted: true }));
  const screen = mount(ResidentScreen);
  await settle();
  native.mockClear().mockResolvedValue(reply({
    ...settled, enabled: false, status: "fault", last: { ...settled.last, outcome: "unknown" },
  }));
  button("Revoke access…")!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "revoke", pin: switched.pin } });
  expect([...screen.querySelectorAll(".resident-worktree dd")].map(d => d.textContent))
    .toEqual([worktree.folder, worktree.branch]);
  expect(screen.textContent).toContain("Revoking access did not remove the worktree or branch");
  expect(screen.textContent).toContain("Delivery unknown");
  expect(screen.textContent).toContain("Disabled");
  expect(screen.querySelector(".resident-observation")).toBeNull();
  expect(screen.querySelector("article button")).toBeNull();
  expect(() => residentEntries(reply({ ...switched, enabled: false, status: "fault" }))).toThrow();
});

it("explains the one-message limit in Russian on the exact session tab", async () => {
  const catalog = (await import("../i18n.ru.json")).default;
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(catalog, "ru", source, ...args));
  const native = setup().mockResolvedValue(reply(messageReady));
  const [selected, select] = createSignal(row);
  vi.spyOn(ui, "selected").mockImplementation(selected);
  const tab = mount(ResidentTab);
  await settle();
  expect(tab.textContent).toContain("Отправку нужно будет подтвердить отдельно");
  select({ ...row, ...created });
  native.mockResolvedValue(reply(switched));
  await residents.refresh();
  expect(tab.textContent).toContain("может предложить одно сообщение");
  native.mockResolvedValue(reply({ ...switched, pending: message }));
  await residents.refresh();
  expect(tab.textContent).toContain("После отправки или отклонения сообщения");
  expect(tab.textContent).toContain(message.text);
  native.mockResolvedValue(reply(settled));
  await residents.refresh();
  expect(tab.textContent).toContain("Только просмотр статуса сессии");
});

it("rejects contradictory message scopes and substitutions for a consumed creation", () => {
  const waiting = { state: "waiting", message: true } as const;
  expect(residentEntries(reply({ ...ready, follow: waiting }))[0].follow).toEqual(waiting);
  for (const patch of [
    { ...ready, follow: waiting, pending: message }, { ...messageReady, pending: message },
    { ...active, pending: message }, { ...switched, pending: proposal },
    { ...switched, pending: { ...message, start: { ...start, tag: `service-${message.token}` } } },
    { ...settled, last: { ...settled.last, token: launched.token } },
    { ...settled, last: launched }, { ...settled, last: null }, { ...settled, pending: { ...message, token: uuid(4) } },
    { ...settled, follow: { state: "active", creation: launched } },
    { ...messageReady, follow: { ...messageReady.follow, creation: launched } },
    ...[false, null, undefined, "true", 1].map(message => ({ ...active, follow: { state: "active", message } })),
    ...[null, undefined, {}, { ...launched, other: true }, { ...launched, outcome: "unknown" },
      { ...launched, session: target.name }, { ...launched, worktree: { ...worktree, branch: "unknown" } },
    ].map(creation => ({ ...settled, follow: { ...settled.follow, creation } })),
  ]) expect(() => residentEntries({ entries: [{ ...item, ...patch }] })).toThrow();
});

it("discards a stale switch and never replays an uncertain confirmation", async () => {
  vi.useFakeTimers();
  const native = setup().mockResolvedValue(reply(ready));
  const screen = mount(ResidentScreen);
  await settle();
  const updated = { ...ready, pin: { ...pin, revision: 7 } };
  native.mockClear().mockResolvedValue(reply(updated));
  void residents.refresh();
  switchButton()!.click();
  await settle();
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", { request: { op: "list" } });
  native.mockClear().mockRejectedValueOnce("unknown");
  switchButton()!.click();
  await settle();
  expect(switchButton()?.disabled).toBe(true);
  expect(screen.querySelector("[role=alert]")?.textContent).toContain("The result is unknown");
  await vi.advanceTimersByTimeAsync(12000);
  expect(native).toHaveBeenCalledExactlyOnceWith("extension_resident", {
    request: { op: "follow", pin: updated.pin, token: launched.token },
  });
  native.mockResolvedValue(reply({ ...active, pin: { ...pin, revision: 8 } }));
  button("Refresh")!.click();
  await settle();
  expect(native).toHaveBeenLastCalledWith("extension_resident", { request: { op: "list" } });
  expect(switchButton()).toBeUndefined();
  expect(screen.textContent).toContain("Read-only access to session status");
});

it("rejects malformed or contradictory observation switches", () => {
  for (const follow of [
    null, undefined, {}, { state: "unknown" }, { state: "waiting", target: created }, { state: "ready" },
    { state: "active" }, { state: "ready", target: created, grant: true },
    ...[
      { name: "codex/another/session" }, { grant: true }, { runId: target.runId }, { sessionId: target.sessionId },
      { conversationId: target.conversationId }, { runId: "invalid" }, { sessionId: undefined },
      { conversationId: "00000000-0000-0000-0000-000000000000" },
    ].map(patch => ({ state: "ready", target: { ...created, ...patch } })),
  ]) expect(() => residentEntries({ entries: [{ ...item, ...ready, follow }] })).toThrow();
  for (const project of ["too/many", "leading ", "with.dot", "with:colon"]) {
    const name = `codex/${project}/${start.tag}`;
    expect(() => residentEntries(reply({
      last: { ...launched, session: name }, follow: { state: "ready", target: { ...created, name } },
    }))).toThrow();
  }
  for (const patch of [
    { last: null }, { last: { ...launched, token: uuid(9) } }, { last: { ...launched, start: false } },
    { last: { ...launched, outcome: "refused" } }, { target: { ...target, name: "claude/example/one" } },
    { target: created, follow: { state: "waiting" } }, { ...active, follow: { state: "active", target: created } },
    { enabled: false, status: "fault" }, { pending: { ...proposal, token: uuid(9) } },
    { ...active, pending: { ...proposal, token: uuid(9) }, admitted: true },
  ]) expect(() => residentEntries({ entries: [{ ...item, ...ready, ...patch }] })).toThrow();
});

it("distinguishes a paused background service from waiting for the first observation", async () => {
  const native = setup().mockResolvedValue(reply({ status: "paused", pending: proposal }));
  const screen = mount(ResidentScreen);
  await settle();
  const status = () => screen.querySelector(".resident-status")?.textContent;
  expect(status()).toBe("Paused");
  expect(screen.textContent).toContain("Settings > Background service");
  expect(screen.textContent).toContain("Last saved view");
  expect(screen.textContent).toContain(proposal.text);
  expect(button("Review and send…")).toBeUndefined();
  expect(button("Reject")).toBeUndefined();
  expect(button("Revoke access…")?.disabled).toBe(false);
  native.mockResolvedValue(reply({ status: "paused" }));
  button("Refresh")!.click();
  await settle();
  expect(button("Advance")).toBeUndefined();
  const current = residents.entries()[0];
  expect(residents.can(current, current.page, { op: "act", id: 8 })).toBe(false);
  native.mockResolvedValue(reply({ status: "waiting" }));
  button("Refresh")!.click();
  await settle();
  expect(status()).toBe("Waiting for session");
  expect(screen.textContent).not.toContain("Settings > Background service");
  expect(button("Advance")?.disabled).toBe(false);
});

it("invalidates old pins on discovery and fails closed on malformed data", async () => {
  const native = setup();
  await residents.refresh();
  const old = residents.entries()[0];
  native.mockResolvedValue(reply({ pin: { generation: uuid(6), revision: 1 } }));
  await residents.refresh();
  expect(residents.can(old, old.page, { op: "act", id: 8 })).toBe(false);
  const current = residents.entries()[0];
  expect(residents.can(current, current.page, { op: "act", id: 9 })).toBe(false);
  native.mockResolvedValue({ entries: [item, item] });
  await residents.refresh();
  expect(residents.can(current, current.page, { op: "act", id: 8 })).toBe(false);
  for (const value of [
    { entries: Array(5).fill(item) }, reply({ pin: { ...pin, revision: 0 } }), reply({ admitted: true }),
    reply({ target: { ...target, sessionId: "00000000-0000-0000-0000-000000000000" } }),
    reply({ pending: { ...proposal, text: "x".repeat(513) } }), reply({ tab: item.page }),
    reply({ page: { ...item.page, title: "fake\u202eorder" } }),
  ]) expect(() => residentEntries(value)).toThrow();
});
