// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { applyGrouping, emptyGrouping } from "../../../store/organization";
import { emptyBatch } from "../../../types";
import type { ChatView } from "../../../bridge";
import { setExtensionEnabled } from "../../../extensions/registry";
import { telegram } from "../../../extensions/messaging/telegram";
import { TelegramForm } from "./Telegram";
import ExternalChatDialog from "../../sessions/ExternalChatDialog";

const mock = vi.hoisted(() => vi.fn());
vi.mock("../../../bridge", async importOriginal => ({
  ...await importOriginal<typeof import("../../../bridge")>(), externalChat: mock,
}));
const empty: ChatView = {
  account: null, bot: null, binding: null, chat: null,
  paused: false, pending: null, candidate: null, group: null, problem: null,
};
const connected: ChatView = { ...empty, account: "account", bot: { id: 8, name: "fixture_bot" } };
const linked: ChatView = { ...connected, binding: "binding", chat: "Group A" };
const target = { title: "codex/example", selection: { computer: "", run: "r", session: "s", conversation: "c" } };
let dispose: (() => void) | undefined;

function pendingStatus() {
  let resolve!: (value: ChatView) => void;
  const promise = new Promise<ChatView>(done => { resolve = done; });
  return { promise, resolve };
}

function mount(session = false, inactive = false) {
  const host = document.createElement("div");
  document.body.append(host);
  dispose = render(() => session ? createComponent(ExternalChatDialog, { ...target, inactive }) : createComponent(TelegramForm, {}), host);
}
function button(label: string) {
  return [...document.querySelectorAll("button")].find(el => el.textContent === label)!;
}
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  mock.mockReset();
  vi.useRealTimers();
});

it("keeps a single borderless loading status while opening Telegram settings", async () => {
  const pending = pendingStatus();
  mock.mockReturnValue(pending.promise);
  const host = document.createElement("div");
  document.body.append(host);
  dispose = render(() => createComponent(telegram.settings.component, {}), host);
  const checkLoading = () => {
    expect(host.querySelectorAll('[role="status"]')).toHaveLength(1);
    expect(host.querySelector('[role="status"]')?.textContent).toBe("Loading settings…");
    expect(host.querySelector('.set-spinner[aria-hidden="true"]')).toBeTruthy();
    expect(host.querySelector(".set-group, button, input")).toBeNull();
  };
  checkLoading();
  await vi.waitFor(() => expect(mock).toHaveBeenCalledOnce());
  checkLoading();
  pending.resolve(connected);
  await vi.waitFor(() => expect(host.textContent).toContain("@fixture_bot"));
  expect(host.querySelector(".set-spinner")).toBeNull();
  expect(host.textContent).not.toContain("Loading settings…");
});

it("replaces a failed Telegram load with a safe error and retries in place", async () => {
  const retry = pendingStatus();
  mock.mockRejectedValueOnce("sensitive details").mockReturnValueOnce(retry.promise);
  mount();
  await vi.waitFor(() => expect(button("Retry")).toBeTruthy());
  expect(document.querySelector('[role="alert"]')?.textContent).toBe("External chat is unavailable.");
  expect(document.querySelector(".set-spinner, .set-group")).toBeNull();
  button("Retry").click();
  expect(document.querySelector('[role="status"]')?.textContent).toBe("Loading settings…");
  expect(document.querySelector('[role="alert"], button')).toBeNull();
  retry.resolve(empty);
  await vi.waitFor(() => expect(document.querySelector("#telegram-token")).toBeTruthy());
  expect(document.querySelector(".set-spinner")).toBeNull();
});

it("closes a pairing when its extension is disabled and releases its ticket", async () => {
  mock.mockResolvedValue({ ...connected, pending: "t" });
  mount(true);
  await vi.waitFor(() => expect(button("Cancel")).toBeTruthy());
  try {
    await setExtensionEnabled("messaging.telegram", false);
    expect(document.querySelector("dialog")).toBeNull();
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "cancel", ticket: "t" }, target.selection);
    dispose?.();
    dispose = undefined;
    mock.mockClear();
    mount(true);
    expect(mock).not.toHaveBeenCalled();
    expect(document.querySelector("dialog")).toBeNull();
  } finally {
    dispose?.();
    dispose = undefined;
    await setExtensionEnabled("messaging.telegram", true);
  }
});

it("keeps the connected settings minimal and explicitly confirms a global disconnect", async () => {
  mock.mockResolvedValue(connected);
  mount();
  await vi.waitFor(() => expect(button("Manage bot")).toBeTruthy());
  expect(button("Disconnect bot")).toBeUndefined();
  button("Manage bot").click();
  expect(document.querySelector("input")).toBeNull();
  expect(document.body.textContent).toContain("@fixture_bot");
  expect(document.body.textContent).not.toContain("Connected chats");
  button("Test connection").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Connection successful"));
  button("Disconnect bot").click();
  expect(mock).toHaveBeenCalledTimes(2);
  button("Disconnect bot").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "disconnect", key: "account" }, undefined);
  expect(document.body.textContent).toContain("Disconnecting…");
  expect(button("Disconnect bot").disabled).toBe(true);
});

it("keeps a polling error visible when the bot configuration passes its test", async () => {
  const problem = "Telegram rate limit reached. Try again later.";
  mock.mockResolvedValue({ ...connected, problem });
  mount();
  await vi.waitFor(() => expect(button("Manage bot")).toBeTruthy());
  expect(button("Disconnect bot")).toBeUndefined();
  button("Manage bot").click();
  button("Test connection").click();
  await vi.waitFor(() => expect(button("Test connection").disabled).toBe(false));
  expect(mock).toHaveBeenCalledTimes(2);
  expect(document.body.textContent).toContain(problem);
  expect(document.body.textContent).not.toContain("Connection successful");
});

it("requires a matching Telegram user before accepting the bot and clears the token field", async () => {
  mock.mockResolvedValueOnce(empty).mockResolvedValueOnce({
    ...empty, bot: connected.bot, pending: "t", candidate: { id: 4, name: "owner" },
  }).mockResolvedValue(connected);
  mount();
  await vi.waitFor(() => expect(document.querySelector("input")).toBeTruthy());
  const token = document.querySelector("input")!;
  expect(token.type).toBe("password");
  token.value = "private-fixture";
  token.dispatchEvent(new Event("input", { bubbles: true }));
  button("Connect").click();
  await vi.waitFor(() => expect(button("Confirm account")).toBeTruthy());
  expect(document.body.textContent).toContain("@owner");
  expect(document.body.innerHTML).not.toContain("private-fixture");
  button("Confirm account").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "confirm", ticket: "t" }, undefined);
});

it("offers settings when there is no configured integration", async () => {
  mock.mockResolvedValue(empty);
  mount(true);
  await vi.waitFor(() => expect(button("Open settings")).toBeTruthy());
  expect(button("Select Telegram Group")).toBeUndefined();
});

it("confirms one group for the selected session and disconnects only that binding", async () => {
  mock.mockResolvedValueOnce(connected).mockResolvedValueOnce({ ...connected, pending: "t", group: "Group A" })
    .mockResolvedValueOnce(linked).mockResolvedValue(connected);
  mount(true);
  await vi.waitFor(() => expect(button("Select Telegram Group")).toBeTruthy());
  expect(button("Connect private topic")).toBeTruthy();
  button("Select Telegram Group").click();
  await vi.waitFor(() => expect(button("Connect")).toBeTruthy());
  expect(document.body.textContent).toContain("Everyone in the group can read");
  expect(document.body.textContent).toContain("You and trusted accounts can message the agent");
  expect(document.body.textContent).toContain("10 MiB per file");
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "select", key: "account" }, target.selection);
  expect(document.body.textContent).toContain("Group A");
  button("Connect").click();
  await vi.waitFor(() => expect(button("Open in Telegram")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "confirm", ticket: "t" }, target.selection);
  button("Disconnect…").click();
  button("Disconnect").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "unlink", key: "binding" }, target.selection);
  expect(document.body.textContent).toContain("Disconnecting…");
  expect(button("Disconnect").disabled).toBe(true);
});

it("cancels the pending selection if the session window is closed", async () => {
  mock.mockResolvedValue({ ...connected, pending: "t" });
  mount(true);
  await vi.waitFor(() => expect(button("Connect")?.disabled).toBe(true));
  dispose?.();
  dispose = undefined;
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "cancel", ticket: "t" }, target.selection);
});

it("keeps disconnect available for an archived binding and prevents pairing it again", async () => {
  mock.mockResolvedValueOnce(linked).mockResolvedValue(connected);
  mount(true, true);
  await vi.waitFor(() => expect(button("Disconnect…")).toBeTruthy());
  button("Disconnect…").click();
  button("Disconnect").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Resume this session"));
  expect(button("Select Telegram Group")).toBeUndefined();
});

it("replaces a stale Connected status on refresh failure and recovers on success", async () => {
  vi.useFakeTimers();
  const problem = "Could not save external chat state. Delivery stopped.";
  mock.mockResolvedValueOnce(linked).mockRejectedValueOnce(problem).mockResolvedValue(linked);
  mount(true);
  await vi.advanceTimersByTimeAsync(0);
  expect(document.body.textContent).toContain("Connected");
  await vi.advanceTimersByTimeAsync(2500);
  expect(document.body.textContent).toContain(problem);
  expect(document.body.textContent).toContain("Needs attention");
  expect(document.body.textContent).not.toContain("Connected");
  await vi.advanceTimersByTimeAsync(2500);
  expect(document.body.textContent).toContain("Connected");
  expect(document.body.textContent).not.toContain(problem);
});

it("refreshes connection status without dismissing a pending confirmation", async () => {
  vi.useFakeTimers();
  mock.mockResolvedValueOnce(linked).mockResolvedValue({ ...linked, paused: true,
    problem: "This connection is paused. Disconnect and pair again." });
  mount(true);
  await vi.advanceTimersByTimeAsync(0);
  button("Disconnect…").click();
  await vi.advanceTimersByTimeAsync(2500);
  expect(document.body.textContent).toContain("Needs attention");
  expect(document.body.textContent).toContain("This connection is paused");
  expect(button("Cancel")).toBeTruthy();
  dispose?.();
  dispose = undefined;
  await vi.advanceTimersByTimeAsync(5000);
  expect(mock).toHaveBeenCalledTimes(2);
});

it("offers cleanup retry without a token field when the credential store was locked", async () => {
  mock.mockResolvedValueOnce({ ...empty, cleanup: true,
    problem: "Unlock the credential store and retry removing the saved token." }).mockResolvedValue(empty);
  mount();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Unlock the credential store"));
  expect(document.querySelector("input")).toBeNull();
  button("Retry").click();
  await vi.waitFor(() => expect(button("Connect")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "status" }, undefined);
});

it("explains an ineligible session before opening a Telegram selector", async () => {
  mock.mockResolvedValue({ ...connected, problem: "External Chat is unavailable for this agent." });
  mount(true);
  await vi.waitFor(() => expect(document.body.textContent).toContain("unavailable for this agent"));
  expect(button("Select Telegram Group")).toBeUndefined();
  expect(mock).toHaveBeenCalledTimes(1);
});

for (const session of [false, true]) {
  const page = session ? "External Chat" : "Telegram settings";
  const ready = session ? connected : empty;
  const waiting = session
    ? { ...connected, pending: "t", group: "Fixture" }
    : { ...empty, pending: "t", bot: connected.bot, candidate: { id: 8, name: "owner" } };

  it(`returns to ${page} when cancelling an expired selection`, async () => {
    mock.mockResolvedValueOnce(waiting).mockRejectedValueOnce("Pairing expired. Start again.").mockResolvedValue(ready);
    mount(session);
    await vi.waitFor(() => expect(button("Cancel")).toBeTruthy());
    button("Cancel").click();
    await vi.waitFor(() => expect(button("Cancel")).toBeUndefined());
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "status" }, session ? target.selection : undefined);
    expect(document.body.textContent).toContain("Pairing expired");
    expect(button(session ? "Select Telegram Group" : "Connect")).toBeTruthy();
  });

  it(`refreshes ${page} once when the selected ticket expires`, async () => {
    vi.useFakeTimers();
    mock.mockResolvedValueOnce({ ...waiting, expires_in_ms: 5000 }).mockResolvedValue(ready);
    mount(session);
    await vi.advanceTimersByTimeAsync(4900);
    expect(mock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(mock).toHaveBeenCalledTimes(2);
    expect(button("Cancel")).toBeUndefined();
    expect(document.body.textContent).toContain("Pairing expired");
  });
}

it("acknowledges only the visible delivery failure on the current binding", async () => {
  mock.mockResolvedValueOnce({ ...linked, missed_notice: "refusal" }).mockResolvedValue(linked);
  mount(true);
  await vi.waitFor(() => expect(button("Dismiss")).toBeTruthy());
  expect(document.body.textContent).toContain("Needs attention");
  expect(document.body.textContent).toContain("not delivered");
  button("Dismiss").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "dismiss", key: "binding", notice: "refusal" }, target.selection);
  await vi.waitFor(() => expect(button("Dismiss")).toBeUndefined());
  expect(document.body.textContent).toContain("Connected");
});

it("pairs and confirms an all-project forum before enabling automatic exports", async () => {
  const forum = { key: "all", project: null, title: "Workspace" };
  const ready = { ...connected, forums: [forum] };
  mock.mockResolvedValueOnce(connected)
    .mockResolvedValueOnce({ ...connected, pending: "pick", group: forum.title })
    .mockResolvedValueOnce(ready)
    .mockResolvedValueOnce({ ...ready, forums: [{ ...forum, automatic: true }] })
    .mockResolvedValue(connected);
  mount();
  await vi.waitFor(() => expect(button("Choose group in Telegram")).toBeTruthy());
  const toggle = () => document.querySelector<HTMLButtonElement>('.tg-groups [role="switch"]')!;
  expect(toggle()).toBeNull();
  expect(document.querySelector('.tg-groups [role="combobox"]')).toBeNull();
  expect(document.body.textContent).toContain("No group selected");
  expect(document.body.textContent).toContain("Select Telegram Group");
  button("Choose group in Telegram").click();
  await vi.waitFor(() => expect(button("Use group")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "select_forum", key: "account", project: null }, undefined);
  expect(document.body.textContent).toContain("Workspace");
  expect(document.body.textContent).toContain("Everyone in this group");
  button("Use group").click();
  await vi.waitFor(() => expect(toggle().disabled).toBe(false));
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "confirm", ticket: "pick" }, undefined);
  expect(toggle().getAttribute("aria-checked")).toBe("false");
  toggle().click();
  await vi.waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "automatic", key: "all", project: null, enabled: true }, undefined);
  button("Unlink").click();
  expect(mock).toHaveBeenCalledTimes(4);
  button("Unlink group").click();
  await vi.waitFor(() => expect(button("Choose group in Telegram")).toBeTruthy());
  expect(toggle()).toBeNull();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "remove_forum", key: "all" }, undefined);
});

it("keeps manual connection available after auto-export without replaying topic creation", async () => {
  const suggested = { key: "project-key", project: "design", title: "Design forum" };
  const notice = "Topic creation is uncertain. Check Telegram before trying again.";
  mock.mockResolvedValueOnce({ ...connected, suggested, export_notice: notice })
    .mockResolvedValue({ ...linked, chat: suggested.title, scope: "project" });
  mount(true);
  await vi.waitFor(() => expect(document.querySelector('[role="alert"]')?.textContent).toBe(notice));
  expect(mock).toHaveBeenCalledTimes(1);
  expect(button("Retry")).toBeUndefined();
  button("Connect to “Design forum”").click();
  await vi.waitFor(() => expect(button("Disconnect…")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "export", key: "project-key" }, target.selection);
  expect(document.body.textContent).not.toContain(notice);
});

it("adds and disables a project topic without asking the bot to leave the group", async () => {
  const suggested = { key: "project-key", project: "design", title: "Design forum" };
  const ready = { ...connected, suggested };
  mock.mockResolvedValueOnce(ready)
    .mockResolvedValueOnce({ ...linked, chat: suggested.title, scope: "project" })
    .mockResolvedValue(ready);
  mount(true);
  await vi.waitFor(() => expect(button("Connect to “Design forum”")).toBeTruthy());
  expect(document.body.textContent).toContain(suggested.title);
  expect(document.body.textContent).toContain("Project group");
  expect(button("Choose another group…")).toBeTruthy();
  button("Connect to “Design forum”").click();
  await vi.waitFor(() => expect(button("Disconnect…")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "export", key: "project-key" }, target.selection);
  expect(button("Disconnect")).toBeUndefined();
  button("Disconnect…").click();
  expect(document.body.textContent).toContain("The topic and its history stay in Telegram.");
  button("Disconnect").click();
  await vi.waitFor(() => expect(button("Connect to “Design forum”")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "unlink", key: "binding" }, target.selection);
});

it("uses the selected Zerus project ID for the topic group, even after the name changes", async () => {
  const setName = (name: string) => applyGrouping({ ...emptyBatch(), grouping: { ...emptyGrouping(), loaded: true,
    headers: [{ id: "p", name, color: null, accessible: true, collapsed: false, is_default: false, palette: 0 }] } });
  setName("Design");
  try {
    mock.mockResolvedValue(connected);
    mount();
    await vi.waitFor(() => expect(button("Choose group in Telegram")).toBeTruthy());
    button("Add project group").click();
    expect(button("Choose group in Telegram")).toBeUndefined();
    document.getElementById("telegram-project")!.click();
    await vi.waitFor(() => expect(button("Design")).toBeTruthy());
    button("Design").click();
    setName("Redesign");
    expect(document.getElementById("telegram-project")?.textContent).toContain("Redesign");
    button("Choose group in Telegram").click();
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "select_forum", key: "account", project: "p" }, undefined);
  } finally {
    applyGrouping({ ...emptyBatch(), grouping: emptyGrouping() });
  }
});

it("shows the handoff steps and permits reopening Telegram without confirming a missing candidate", async () => {
  mock.mockResolvedValueOnce({ ...connected, pending: "first", forum_project: "p" })
    .mockResolvedValueOnce({ ...connected, pending: "second", forum_project: "p", group: "Product" })
    .mockResolvedValue(connected);
  mount();
  await vi.waitFor(() => expect(button("Open Telegram again")).toBeTruthy());
  expect(button("Use group")).toBeUndefined();
  expect(document.querySelectorAll("ol li")).toHaveLength(3);
  expect(document.body.textContent).toContain("manage topics");
  button("Open Telegram again").click();
  await vi.waitFor(() => expect(button("Use group")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "select_forum", project: "p", key: "account" }, undefined);
  expect(document.body.textContent).toContain("Product");
  expect(document.body.textContent).toContain("add sessions manually");
  button("Cancel").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "cancel", ticket: "second" }, undefined);
  await vi.waitFor(() => expect(button("Add project group")).toBeTruthy());
});

it("opens the selected Telegram group by opaque key even when two groups have the same title", async () => {
  const forums = [
    { key: "shared", project: null, title: "Team" },
    { key: "dedicated", project: "p", title: "Team" },
  ];
  mock.mockResolvedValue({ ...connected, forums });
  mount();
  const links = () => document.querySelectorAll<HTMLButtonElement>('.tg-route [role="link"]');
  await vi.waitFor(() => expect(links()).toHaveLength(2));
  for (const [index, forum] of forums.entries()) {
    const link = links()[index];
    expect(link.getAttribute("aria-label")).toBe("Open “Team” in Telegram");
    expect(link.textContent).toBe("Team");
    link.click();
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "open_forum", key: forum.key }, undefined);
    await vi.waitFor(() => expect(links()[index].disabled).toBe(false));
  }
  expect(mock.mock.calls.map(c => c[1].op)).toEqual(["status", "open_forum", "open_forum"]);
});

it("shows each current destination and explains the fallback before unlinking a project", async () => {
  const shared = { key: "g", project: null, title: "Shared", automatic: true };
  const project = { key: "d", project: "p", title: "Studio" };
  applyGrouping({ ...emptyBatch(), grouping: { ...emptyGrouping(), loaded: true,
    headers: [{ id: "p", name: "Design", color: null, accessible: true, collapsed: false, is_default: false, palette: 0 }] } });
  try {
    mock.mockResolvedValueOnce({ ...connected, forums: [shared, project] })
      .mockResolvedValue({ ...connected, forums: [shared] });
    mount();
    await vi.waitFor(() => expect(button("Change group")).toBeTruthy());
    expect(document.body.textContent).toContain("To connect an existing session");
    expect(document.body.textContent).toContain("Studio");
    document.querySelector<HTMLButtonElement>('[aria-label="Unlink Studio"]')!.click();
    expect(document.body.textContent).toContain("New exports for this project will go to Shared");
    expect(mock).toHaveBeenCalledTimes(1);
    button("Unlink group").click();
    await vi.waitFor(() => expect(button("Add project group")).toBeTruthy());
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "remove_forum", key: "d" }, undefined);
    expect(document.body.textContent).not.toContain("Studio");
    expect(document.body.textContent).toContain("Shared");
  } finally {
    applyGrouping({ ...emptyBatch(), grouping: emptyGrouping() });
  }
});

it("changes one project group without changing the shared default or a sibling", async () => {
  const forums = [
    { key: "shared", project: null, title: "Workspace", automatic: true },
    { key: "one", project: "p", title: "Team A", automatic: false },
    { key: "two", project: "q", title: "Team B", automatic: false },
  ];
  applyGrouping({ ...emptyBatch(), grouping: { ...emptyGrouping(), loaded: true,
    headers: ["p", "q"].map(id => ({ id, name: id.toUpperCase(), color: null, accessible: true, collapsed: false, is_default: false, palette: 0 })) } });
  try {
    mock.mockResolvedValueOnce({ ...connected, forums })
      .mockResolvedValue({ ...connected, forums: forums.map(f => f.project === "p" ? { ...f, automatic: true } : f) });
    mount();
    const switches = () => [...document.querySelectorAll<HTMLButtonElement>('.tg-groups [role="switch"]')];
    const states = () => switches().map(el => el.getAttribute("aria-checked"));
    await vi.waitFor(() => expect(states()).toEqual(["true", "false", "false"]));
    expect(new Set(switches().map(el => el.id)).size).toBe(3);
    const [shared, first, second] = switches();
    for (const [control, title] of [[shared, "Workspace"], [first, "Team A"], [second, "Team B"]] as const) {
      expect(control.textContent).toBe("Auto-export");
      expect(control.parentElement?.querySelector(".tg-route")?.textContent).toContain(title);
      expect(control.parentElement?.querySelector(".tg-buttons")).toBeTruthy();
    }
    const tip = () => document.querySelector('[role="tooltip"]');
    expect(tip()).toBeNull();
    first.dispatchEvent(new MouseEvent("mouseenter"));
    expect(tip()?.textContent).toContain("“P” to “Team A”");
    expect(tip()?.textContent).not.toContain("Team B");
    expect(first.getAttribute("aria-describedby")).toBe(tip()?.id);
    first.dispatchEvent(new MouseEvent("mouseleave"));
    expect(tip()).toBeNull();
    shared.focus();
    expect(tip()?.textContent).toContain("“Workspace” by default");
    shared.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(tip()).toBeNull();
    second.focus();
    expect(tip()?.textContent).toContain("“Q” to “Team B”");
    second.blur();
    expect(tip()).toBeNull();
    expect(mock).toHaveBeenCalledTimes(1);
    switches()[1].click();
    await vi.waitFor(() => expect(states()).toEqual(["true", "true", "false"]));
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "automatic", key: "one", project: "p", enabled: true }, undefined);
  } finally {
    applyGrouping({ ...emptyBatch(), grouping: emptyGrouping() });
  }
});

it("opts a project out of the shared group default and lets it inherit again", async () => {
  const shared = { key: "all", project: null, title: "Workspace", automatic: true };
  const ready = { ...connected, forums: [shared] };
  applyGrouping({ ...emptyBatch(), grouping: { ...emptyGrouping(), loaded: true,
    headers: [{ id: "p", name: "Design", color: null, accessible: true, collapsed: false, is_default: false, palette: 0 }] } });
  try {
    mock.mockResolvedValueOnce(ready)
      .mockResolvedValueOnce({ ...connected, forums: [{ ...shared, overrides: { p: false } }] })
      .mockResolvedValue(ready);
    mount();
    await vi.waitFor(() => expect(button("Customize by project")).toBeTruthy());
    button("Customize by project").click();
    document.getElementById("telegram-exception")!.click();
    await vi.waitFor(() => expect(button("Design")).toBeTruthy());
    button("Design").click();
    const toggle = () => document.querySelector<HTMLButtonElement>('[aria-label="Auto-export for Design"]');
    expect(toggle()?.getAttribute("aria-checked")).toBe("true");
    toggle()!.click();
    await vi.waitFor(() => expect(button("Use default")).toBeTruthy());
    expect(toggle()?.getAttribute("aria-checked")).toBe("false");
    expect(toggle()?.parentElement?.querySelector("bdi")?.textContent).toBe("Design");
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "automatic", key: "all", project: "p", enabled: false }, undefined);
    button("Use default").click();
    await vi.waitFor(() => expect(toggle()).toBeNull());
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "inherit_automatic", key: "all", project: "p" }, undefined);
  } finally {
    applyGrouping({ ...emptyBatch(), grouping: emptyGrouping() });
  }
});

it("names the suggested group and only opens the picker for another group", async () => {
  mock.mockResolvedValueOnce({ ...connected, suggested: { key: "all", project: null, title: "Workspace" } })
    .mockResolvedValue({ ...connected, pending: "t" });
  mount(true);
  await vi.waitFor(() => expect(button("Connect to “Workspace”")).toBeTruthy());
  expect(document.body.textContent).toContain("Shared group");
  expect(document.getElementById("chat-integration")).toBeNull();
  button("Choose another group…").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "select", key: "account" }, target.selection);
});

function progressSwitch() {
  return document.querySelector<HTMLButtonElement>('.chat-progress [role="switch"]')!;
}

it("opts into progress on confirmation for this session only", async () => {
  mock.mockResolvedValueOnce(connected).mockResolvedValueOnce({ ...connected, pending: "t", group: "Group A" })
    .mockResolvedValue({ ...linked, updates: true });
  mount(true);
  await vi.waitFor(() => expect(button("Select Telegram Group")).toBeTruthy());
  expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(false);
  expect(progressSwitch().getAttribute("aria-label")).toBe("Send progress updates");
  progressSwitch().click();
  button("Select Telegram Group").click();
  await vi.waitFor(() => expect(button("Connect")).toBeTruthy());
  expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(true);
  button("Connect").click();
  await vi.waitFor(() => expect(button("Open in Telegram")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "confirm", ticket: "t", updates: true }, target.selection);
  expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(true);
});

it("saves progress on a topic and can turn it off without disconnecting", async () => {
  const suggested = { key: "all", project: null, title: "Forum" };
  const topic = { ...linked, chat: suggested.title, scope: "global" };
  mock.mockResolvedValueOnce({ ...connected, suggested })
    .mockResolvedValueOnce({ ...topic, updates: true }).mockResolvedValue({ ...topic, updates: false });
  mount(true);
  await vi.waitFor(() => expect(button("Connect to “Forum”")).toBeTruthy());
  progressSwitch().click();
  button("Connect to “Forum”").click();
  await vi.waitFor(() => expect(button("Disconnect…")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "export", key: "all", updates: true }, target.selection);
  expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(true);
  progressSwitch().click();
  await vi.waitFor(() => expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(false));
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "updates", key: "binding", enabled: false }, target.selection);
  expect(button("Disconnect…")).toBeTruthy();
});

it("keeps the previous progress preference on a rejected change", async () => {
  mock.mockResolvedValueOnce(linked).mockRejectedValueOnce("Could not save external chat state. Delivery stopped.").mockResolvedValue(linked);
  mount(true);
  await vi.waitFor(() => expect(button("Open in Telegram")).toBeTruthy());
  progressSwitch().click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "updates", key: "binding", enabled: true }, target.selection);
  await vi.waitFor(() => expect(document.body.textContent).toContain("Could not save external chat state. Delivery stopped."));
  expect(progressSwitch().getAttribute("aria-checked") === "true").toBe(false);
});

it("shows the voice destination before enabling it and turns it off for this bot", async () => {
  const voice = { name: "Team speech", computer: "studio", profile_id: "team", adapter: "openai_http" as const };
  mock.mockResolvedValueOnce(connected)
    .mockResolvedValueOnce({ ...connected, voice_options: [{ key: "provider-ticket", provider: voice }] })
    .mockResolvedValueOnce({ ...connected, voice })
    .mockResolvedValueOnce(connected);
  mount();
  await vi.waitFor(() => expect(button("Choose provider")).toBeTruthy());
  expect(mock).toHaveBeenCalledTimes(1);
  button("Choose provider").click();
  await vi.waitFor(() => expect(button("Enable voice notes")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "voice_options", key: "account" }, undefined);
  expect(document.body.textContent).toContain("HTTP service configured for Team speech on studio");
  button("Enable voice notes").click();
  await vi.waitFor(() => expect(button("Turn off voice notes")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "voice", key: "account", choice: "provider-ticket" }, undefined);
  button("Turn off voice notes").click();
  await vi.waitFor(() => expect(button("Choose provider")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "voice", key: "account", choice: null }, undefined);
});

it("offers setup guidance when no voice profiles are available", async () => {
  mock.mockResolvedValueOnce(connected).mockResolvedValueOnce({ ...connected, voice_options: [] });
  mount();
  await vi.waitFor(() => expect(button("Choose provider")).toBeTruthy());
  button("Choose provider").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Settings → Voice"));
  expect(button("Enable voice notes")).toBeUndefined();
  button("Cancel").click();
  expect(button("Choose provider")).toBeTruthy();
});

it("requires a second owner action to grant access and never takes a user ID from the renderer", async () => {
  const panel = { owner: { name: "person", id: 7 }, members: [], inherited: false, can_inherit: false, ticket: null, candidate: null };
  const state = { ...connected, forums: [{ key: "all", title: "Shared", project: null }] };
  mock.mockResolvedValueOnce(state).mockResolvedValueOnce({ ...state, access: panel })
    .mockResolvedValueOnce({ ...state, access: { ...panel, ticket: "selection", candidate: { id: 9, name: "@visitor" } } })
    .mockResolvedValue({ ...state, access: panel });
  mount();
  await vi.waitFor(() => expect(button("Access")).toBeTruthy());
  button("Access").click();
  await vi.waitFor(() => expect(button("Add account via Telegram")).toBeTruthy());
  expect(document.body.textContent).toContain("@person (7)");
  button("Add account via Telegram").click();
  await vi.waitFor(() => expect(button("Grant access")).toBeTruthy());
  expect(document.body.textContent).toContain("@visitor (9)");
  expect(document.body.textContent).toContain("agent’s current permissions");
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "access", key: "all", project: null, action: { kind: "choose" } }, undefined);
  const admin = document.querySelector<HTMLInputElement>(".tg-access input")!;
  expect(admin.checked).toBe(false);
  admin.click();
  button("Grant access").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "access", key: "all", project: null,
    action: { kind: "confirm", ticket: "selection", manager: true } }, undefined);
});

it("shows inherited users read-only until the owner confirms a session override", async () => {
  const access = { owner: { name: "person", id: 7 }, members: [{ key: "m", person: { name: "@visitor", id: 8 }, manager: true, guest: false }],
    inherited: true, can_inherit: true, ticket: null, candidate: null };
  mock.mockResolvedValueOnce(linked).mockResolvedValue({ ...linked, access });
  mount(true);
  await vi.waitFor(() => expect(document.querySelector(".chat-access")).toBeTruthy());
  document.querySelector<HTMLButtonElement>(".chat-access")!.click();
  await vi.waitFor(() => expect(button("Use separate list")).toBeTruthy());
  expect(button("Revoke")).toBeUndefined();
  expect(document.body.textContent).toContain("/allow");
  button("Use separate list").click();
  expect(mock).toHaveBeenCalledTimes(2);
  button("Confirm").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "access", key: "binding", project: null,
    action: { kind: "customize" } }, target.selection);
});

it("keeps separate group messages by default and offers edits without banners", async () => {
  mock.mockResolvedValueOnce({ ...connected, update_defaults: { enabled: true, projects: {} } })
    .mockResolvedValue({ ...connected, update_defaults: { enabled: true, projects: {}, separate_messages: false } });
  mount();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Separate messages"));
  expect(document.body.textContent).toContain("Telegram may still show a banner");
  document.querySelector<HTMLElement>('[aria-label="Progress in groups"]')!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("No new messages"));
  const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(e => e.textContent?.includes("No new messages"))!;
  option.click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "group_progress", key: "account", separate_messages: false }, undefined);
  await vi.waitFor(() => expect(document.body.textContent).toContain("typing indicator"));
});

it("shows the default collection timer and lets the owner require manual confirmation", async () => {
  mock.mockResolvedValueOnce(connected).mockResolvedValue({ ...connected, collection_delay: "manual" });
  mount();
  await vi.waitFor(() => expect(document.body.textContent).toContain("After 10 seconds"));
  document.querySelector<HTMLElement>('[aria-label="Send collected messages"]')!.click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Only on confirmation"));
  const manual = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(e => e.textContent?.includes("Only on confirmation"))!;
  manual.click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "collection_delay", key: "account", delay: "manual" }, undefined);
  await vi.waitFor(() => expect(document.body.textContent).toContain("Forwards and photos wait for Send now"));
});


it("shows a Telegram group rule ahead of the project and restores it from the session", async () => {
  const state = { ...linked, updates: false, update_group: false, update_project: "Studio" };
  mock.mockResolvedValueOnce(state).mockResolvedValueOnce({ ...state, updates: true, update_override: true })
    .mockResolvedValue(state);
  mount(true);
  await vi.waitFor(() => expect(button("Same as Telegram group")).toBeTruthy());
  expect(progressSwitch().getAttribute("aria-checked")).toBe("false");
  progressSwitch().click();
  await vi.waitFor(() => expect(button("Use group rule")).toBeTruthy());
  button("Use group rule").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "updates", key: "binding", enabled: null }, target.selection);
  await vi.waitFor(() => expect(progressSwitch().getAttribute("aria-checked")).toBe("false"));
});

it("changes and resets a Telegram group override by opaque key", async () => {
  const group = { title: "Work", key: "opaque", enabled: false };
  mock.mockResolvedValueOnce({ ...connected, group_rules: [group] })
    .mockResolvedValueOnce({ ...connected, group_rules: [{ ...group, enabled: true }] })
    .mockResolvedValue(connected);
  mount();
  const control = () => document.querySelector<HTMLButtonElement>('[aria-label="Progress updates in group Work"]');
  await vi.waitFor(() => expect(control()).toBeTruthy());
  expect(document.body.textContent).toContain("/progress");
  control()!.click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "forum_updates", key: "opaque", enabled: true }, undefined);
  await vi.waitFor(() => expect(control()!.getAttribute("aria-checked")).toBe("true"));
  button("Use project settings").click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "forum_updates", key: "opaque", enabled: null }, undefined);
  await vi.waitFor(() => expect(control()).toBeNull());
});

it("shows the effective project rule, session override, reset and sender summary", async () => {
  const inherited = { ...linked, scope: "session", updates: true, update_project: "Studio", trusted_count: 0 };
  mock.mockResolvedValueOnce(inherited).mockResolvedValueOnce({ ...inherited, updates: false, update_override: false })
    .mockResolvedValue(inherited);
  mount(true);
  await vi.waitFor(() => expect(button("As in project Studio")).toBeTruthy());
  expect(document.querySelector(".chat-destination .chat-badge")?.getAttribute("data-scope")).toBe("session");
  expect(document.querySelector(".chat-access")?.textContent).toContain("Only you");
  expect(progressSwitch().getAttribute("aria-checked")).toBe("true");
  progressSwitch().click();
  await vi.waitFor(() => expect(button("Use project rule")).toBeTruthy());
  expect(progressSwitch().getAttribute("aria-checked")).toBe("false");
  button("Use project rule").click();
  await vi.waitFor(() => expect(button("As in project Studio")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "updates", key: "binding", enabled: null }, target.selection);
  expect(progressSwitch().getAttribute("aria-checked")).toBe("true");
});

it("keeps explicit off when connecting under an enabled default", async () => {
  mock.mockResolvedValueOnce({ ...connected, updates: true, suggested: { key: "all", project: null, title: "Forum" } })
    .mockResolvedValue({ ...linked, updates: false, update_override: false });
  mount(true);
  await vi.waitFor(() => expect(button("Same as all projects")).toBeTruthy());
  progressSwitch().click();
  button("Connect to “Forum”").click();
  await vi.waitFor(() => expect(button("Open in Telegram")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "export", key: "all", updates: false }, target.selection);
});

it("changes progress independently of auto-export, resets projects and explains the three scopes", async () => {
  applyGrouping({ ...emptyBatch(), grouping: { ...emptyGrouping(), loaded: true,
    headers: ["p", "q"].map(id => ({ id, name: id.toUpperCase(), color: null, accessible: true, collapsed: false, is_default: false, palette: 0 })) } });
  try {
    const state = { ...connected, forums: [{ key: "shared", project: null, title: "Shared", automatic: true }] };
    mock.mockResolvedValueOnce({ ...state, update_defaults: { enabled: false, projects: { p: false } } })
      .mockResolvedValueOnce({ ...state, update_defaults: { enabled: true, projects: { p: false } } })
      .mockResolvedValue({ ...state, update_defaults: { enabled: true, projects: {} } });
    mount();
    const switches = () => [...document.querySelectorAll<HTMLButtonElement>('.tg-progress [role="switch"]')];
    await vi.waitFor(() => expect(switches().length).toBe(2));
    expect([...document.querySelectorAll(".tg-colors [data-scope]")].map(e => e.getAttribute("data-scope")))
      .toEqual(["global", "project", "session"]);
    switches()[0].click();
    await vi.waitFor(() => expect(switches()[0].getAttribute("aria-checked")).toBe("true"));
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "update_defaults", key: "account", project: null, enabled: true }, undefined);
    expect(switches()[1].getAttribute("aria-checked")).toBe("false");
    button("Use global rule").click();
    await vi.waitFor(() => expect(switches().length).toBe(1));
    expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "update_defaults", key: "account", project: "p", enabled: null }, undefined);
    expect(button("Customize another project")).toBeTruthy();
  } finally {
    applyGrouping({ ...emptyBatch(), grouping: emptyGrouping() });
  }
});

it("previews ten photos at both pixel densities and sends only a bundled choice on explicit sync", async () => {
  mock.mockResolvedValueOnce({ ...connected, profile: { avatar: "mark", status: "custom" } })
    .mockResolvedValue({ ...connected, profile: { avatar: "ambush", status: "synced" } });
  mount();
  await vi.waitFor(() => expect(button("Sync profile…")).toBeTruthy());
  expect(document.body.textContent).toContain("left unchanged");
  button("Sync profile…").click();
  const previews = Array.from(document.querySelectorAll<HTMLImageElement>(".tg-avatar-list img"));
  const ids = ["original", "carapace", "watcher", "shadow", "hood_armor", "larva", "squint", "ambush", "crest", "sting"];
  expect(previews.map(img => img.getAttribute("src"))).toEqual(ids.map(id => `/telegram/${id}-64.webp`));
  expect(previews.map(img => img.getAttribute("srcset"))).toEqual(
    ids.map(id => `/telegram/${id}-64.webp 1x, /telegram/${id}-128.webp 2x`));
  expect(button("Shadow").getAttribute("aria-pressed")).toBe("true");
  button("Ambush").click();
  expect(button("Ambush").getAttribute("aria-pressed")).toBe("true");
  expect(document.body.textContent).toContain("for @fixture_bot");
  expect(mock).toHaveBeenCalledTimes(1);
  button("Cancel").click();
  expect(mock).toHaveBeenCalledTimes(1);
  button("Sync profile…").click();
  expect(button("Shadow").getAttribute("aria-pressed")).toBe("true");
  button("Ambush").click();
  button("Sync profile").click();
  await vi.waitFor(() => expect(document.body.textContent).toContain("Zerus profile applied"));
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "sync_profile", key: "account", avatar: "ambush" }, undefined);
  const photo = document.querySelector(".tg-bot .tg-profile-icon");
  expect(photo?.getAttribute("src")).toBe("/telegram/ambush-36.webp");
  expect(photo?.getAttribute("srcset")).toBe("/telegram/ambush-36.webp 1x, /telegram/ambush-72.webp 2x");
  button("Sync profile…").click();
  expect(button("Ambush").getAttribute("aria-pressed")).toBe("true");
});

it("offers Shadow when no saved photo exists and keeps an earlier choice visible when collapsed", async () => {
  mock.mockResolvedValue(connected);
  mount();
  await vi.waitFor(() => expect(button("Sync profile…")).toBeTruthy());
  button("Sync profile…").click();
  expect(button("Shadow").getAttribute("aria-pressed")).toBe("true");
  expect(button("Frost")).toBeUndefined();
  button("More photos").click();
  const extra = Array.from(document.querySelectorAll(".tg-avatar-list img")).slice(10);
  expect(extra.map(img => img.getAttribute("src"))).toEqual(
    ["frost", "chitin", "prism", "flame", "platinum"].map(id => `/telegram/${id}-64.webp`));
  button("Frost").click();
  button("Show less").click();
  expect(button("Frost").getAttribute("aria-pressed")).toBe("true");
  expect(button("Zerus mark")).toBeUndefined();
  expect(mock).toHaveBeenCalledTimes(1);
});

it.each(["mark", "chat", "pilot", "jade", "orbit"])("only shows retired %s in the current bot header", async avatar => {
  mock.mockResolvedValue({ ...connected, profile: { avatar, status: "synced" } });
  mount();
  await vi.waitFor(() => expect(button("Sync profile…")).toBeTruthy());
  expect(document.querySelector(".tg-bot img")?.getAttribute("src")).toBe(`/telegram/${avatar}-36.webp`);
  button("Sync profile…").click();
  expect(document.querySelector(".tg-earlier-photo")).toBeNull();
  button("More photos").click();
  expect(document.querySelectorAll(".tg-avatar-list img")).toHaveLength(15);
  expect(document.querySelector(`.tg-profile img[src^="/telegram/${avatar}-"]`)).toBeNull();
  expect(button("Shadow").getAttribute("aria-pressed")).toBe("true");
  button("Cancel").click();
  expect(mock).toHaveBeenCalledTimes(1);
});

it("retains a previously selected photo without offering the other retired designs", async () => {
  mock.mockResolvedValue({ ...connected, profile: { avatar: "fold", status: "synced" } });
  mount();
  await vi.waitFor(() => expect(button("Sync profile…")).toBeTruthy());
  button("Sync profile…").click();
  expect(button("Paper Z").getAttribute("aria-pressed")).toBe("true");
  expect(document.querySelectorAll(".tg-avatar-list img")).toHaveLength(10);
  expect(document.querySelector(".tg-earlier-photo img")?.getAttribute("src")).toBe("/telegram/fold-36.webp");
  button("Shadow").click();
  button("Paper Z").click();
  expect(button("Paper Z").getAttribute("aria-pressed")).toBe("true");
  expect(button("Shadow").getAttribute("aria-pressed")).toBe("false");
  button("More photos").click();
  expect(button("Frost").getAttribute("aria-pressed")).toBe("false");
  expect(document.querySelector('img[src="/telegram/buddy-64.webp"]')).toBeNull();
  button("Cancel").click();
  expect(mock).toHaveBeenCalledTimes(1);
});

it("refreshes sync status and keeps a profile failure separate from the connection", async () => {
  vi.useFakeTimers();
  mock.mockResolvedValueOnce({ ...connected, profile: { avatar: "mark", status: "syncing" } })
    .mockResolvedValue({ ...connected, profile: { avatar: "mark", status: "incomplete" } });
  mount();
  await vi.advanceTimersByTimeAsync(0);
  expect(button("Sync profile…").disabled).toBe(true);
  await vi.advanceTimersByTimeAsync(1000);
  expect(button("Sync profile…").disabled).toBe(false);
  expect(document.body.textContent).toContain("Profile sync was not completed");
  expect(document.body.textContent).toContain("Bot connected");
  await vi.advanceTimersByTimeAsync(3000);
  expect(mock).toHaveBeenCalledTimes(2);
});


it("connects a private topic by account key and requires confirmation before changing audiences", async () => {
  const suggested = { key: "team", project: "design", title: "Design forum" };
  const privateLink = { ...linked, chat: "@fixture_bot", private_topic: true, suggested };
  mock.mockResolvedValueOnce({ ...connected, suggested })
    .mockResolvedValueOnce(privateLink)
    .mockResolvedValueOnce({ ...linked, scope: "project", suggested });
  mount(true);
  await vi.waitFor(() => expect(button("Connect to “Design forum”")).toBeTruthy());
  document.querySelector<HTMLButtonElement>(".chat-choices button")!.click();
  expect(button("Connect to “Design forum”")).toBeUndefined();
  expect(document.body.textContent).not.toContain("Everyone in the group can read");
  progressSwitch().click();
  button("Connect private topic").click();
  await vi.waitFor(() => expect(button("Open in Telegram")).toBeTruthy());
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "private_topic", key: "account", updates: true }, target.selection);
  expect(document.querySelector(".chat-access")).toBeNull();
  button("Move to “Design forum”").click();
  expect(document.body.textContent).toContain("remembers the private conversation");
  button("Cancel").click();
  expect(mock).toHaveBeenCalledTimes(2);
  button("Move to “Design forum”").click();
  document.querySelector<HTMLButtonElement>(".dlg-foot .primary")!.click();
  expect(mock).toHaveBeenLastCalledWith("messaging.telegram", { op: "move_topic", key: "binding", destination: "team" }, target.selection);
  await vi.waitFor(() => expect(button("Move to private topic")).toBeTruthy());
});
