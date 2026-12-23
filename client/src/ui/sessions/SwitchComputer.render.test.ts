// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { emptyUsage } from "../../types";
import type { ActionRow } from "./actions-ui";

vi.mock("../../store/organization", () => ({ groupOf: () => "ungrouped" }));
vi.mock("../../store/actions", () => ({ notify: vi.fn(), perform: vi.fn() }));
vi.mock("../../store/ui", () => ({ now: () => 1_000_020 }));
vi.mock("../../store/catalog", () => ({
  catalog: { rows: { source: { accountId: "native-codex", status: "ready", runId: "run" } }, computers: { "": {}, source: {}, target: {}, offline: {}, mirror: {} } },
  computerConnected: (host: string) => host !== "offline", agentKind: (agent: string) => agent,
}));
vi.mock("../../store/machines", async () => {
  const { createMutable } = await import("solid-js/store");
  return { machineCards: createMutable({
    "": { machine_id: "local", host: "desktop" }, source: { machine_id: "a", platform: "linux" }, mirror: { machine_id: "a" },
    target: { machine_id: "b" }, offline: { machine_id: "c" },
  }) };
});
vi.mock("../../bridge", () => ({
  accountFiltersView: vi.fn(),
  launchAccounts: vi.fn(async () => ({ loaded: true, groups: [
    { members: [member("source", "native-codex"), member("source", "other")] },
  ] })),
  onLaunchAccountsChanged: () => () => {},
  launchAccountsClose: vi.fn(async () => {}),
}));
vi.mock("../components/FolderBrowser", () => ({ FolderBrowserDialog: () => null }));
vi.mock("../../i18n", () => ({
  trNoop: (text: string) => text,
  tr: (text: string, ...args: string[]) => args.reduce((out, arg, i) => out.replace(`%${i + 1}`, arg), text),
}));
import SwitchDialog from "./SwitchDialog";
import { perform } from "../../store/actions";
import { catalog } from "../../store/catalog";
import { machineCards } from "../../store/machines";
import { accountFiltersView } from "../../bridge";

const member = (host: string, id: string, state = "ready") => ({
  key: host + id, host, id, label: id, provider: "codex", online: true, installed: true, auth_revision: id + "-rev",
  usage: emptyUsage("codex"), state,
});
let dispose: (() => void) | undefined;
afterEach(() => { dispose?.(); document.body.replaceChildren(); vi.clearAllMocks(); });
const field = (id: string) => document.getElementById(id) as HTMLInputElement;
const move = () => document.querySelector<HTMLButtonElement>('[type="submit"]')!;
function choose(id: string, value: string) {
  field(id).click();
  document.querySelector<HTMLElement>(`#${id}-listbox [data-value="${value}"]`)!.click();
}
function input(id: string, value: string) {
  field(id).value = value;
  field(id).dispatchEvent(new Event("input", { bubbles: true }));
}
function mount(overrides: Partial<ActionRow> = {}) {
  const row = { key: "source", computer: "source", cmd: "codex", name: "codex/project/review",
    state: "running", runId: "run", conversationId: "conv", ...overrides } as ActionRow;
  dispose = render(() => createComponent(SwitchDialog, { row, close: vi.fn() }), document.body);
}
async function open(same = true) {
  vi.mocked(accountFiltersView).mockResolvedValueOnce({ accounts: [
    { key: same ? "account:codex\nid:verified" : "profile:unknown", members: [member("source", "native-codex"), member("target", "work")] },
    { key: "profile:local", members: [member("target", "native-codex")] },
    { key: "profile:out", members: [member("target", "out", "signed-out")] },
  ] } as never);
  mount();
  expect(field("switch-computer").textContent).toBe("source");
  expect(field("switch-tag").value).toBe("review");
  expect(field("move-mode")).toBeNull();
  expect(field("move-path")).toBeNull();
  expect(accountFiltersView).not.toHaveBeenCalled();
  expect(move().textContent?.trim()).toBe("Switch");
  choose("switch-computer", "target");
  await vi.waitFor(() => expect(field("switch-account-0")?.textContent).toContain(same ? "Same account" : "native-codex"));
  expect(move().textContent?.trim()).toBe("Pause and move");
  expect(field("switch-account-label").textContent).toBe("Codex account");
  expect(document.querySelector('input[type="checkbox"]')).toBeNull();
  expect(move().disabled).toBe(true);
  input("move-path", "/work/target");
}

describe("Switch between computers", () => {
  it("uses the visible session name while keeping the full address for commands", async () => {
    const sessionId = "01234567-89ab-cdef-0123-456789abcdef";
    const name = "codex/project/review--sid-" + sessionId;
    mount({ name, sessionId });
    expect(field("switch-tag").value).toBe("review");
    await vi.waitFor(() => expect(move().disabled).toBe(false));
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.objectContaining({ name }), expect.objectContaining({ tag: "review" }));
  });
  it("blocks submission when the selected alias changes machines", async () => {
    await open();
    try {
      machineCards.target.machine_id = "replacement";
      expect(move().disabled).toBe(true);
      expect(document.body.textContent).toContain("Computer unavailable or changed");
      document.querySelector("form")!.requestSubmit();
      expect(perform).not.toHaveBeenCalled();
    } finally { machineCards.target.machine_id = "b"; }
  });
  it("uses the matching login on a different profile and sends a history-only move by default", async () => {
    await open();
    expect(accountFiltersView).toHaveBeenCalledWith(true, ["source", "target"]);
    expect(field("switch-account-0").textContent).toContain("Same account");
    expect(field("switch-account-0").getAttribute("aria-selected")).toBe("true");
    expect(field("switch-account-2").getAttribute("aria-disabled")).toBe("true");
    expect(move().disabled).toBe(false);
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.anything(), {
      kind: "move_computer", source_machine: "a", destination_machine: "b", destination: "target", agent: "codex",
      source_account: "native-codex", account_id: "work", auth_revision: "work-rev", tag: "review", folder: "/work/target", changes: false,
    });
  });
  it("requires a deliberate choice on an unknown login and can include Git changes", async () => {
    await open(false);
    expect(move().disabled).toBe(true);
    field("switch-account-2").click();
    expect(move().disabled).toBe(true);
    field("switch-account-0").click();
    choose("move-mode", "git");
    expect(document.body.textContent).toContain("detached worktree");
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ changes: true, account_id: "native-codex" }));
  });

  it("returns to the original account choices without losing the name or sending a move", async () => {
    await open();
    input("switch-tag", "another");
    choose("move-mode", "git");
    choose("switch-computer", "source");
    expect(field("move-path")).toBeNull();
    expect(field("move-mode")).toBeNull();
    expect(field("switch-tag").value).toBe("another");
    expect(move().disabled).toBe(false);
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.anything(), {
      kind: "switch", agent: "codex", account_id: "other", tag: "another", archive: true,
    });
  });
  it("resets folder and Git on changing targets and can move a saved session to this computer", async () => {
    vi.mocked(accountFiltersView).mockResolvedValue({ accounts: [
      { key: "account:match", members: [member("source", "native-codex"), member("", "here"), member("target", "there")] },
    ] } as never);
    mount({ state: "saved" });
    choose("switch-computer", "target");
    input("move-path", "/other/target");
    choose("move-mode", "git");
    choose("switch-computer", "");
    expect(field("switch-computer").textContent).toBe("desktop");
    expect(field("move-path").value).toBe("");
    expect(field("move-mode").textContent).toBe("Use an existing folder");
    expect(move().textContent?.trim()).toBe("Move session");
    input("move-path", "/local/path");
    await vi.waitFor(() => expect(move().disabled).toBe(false));
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({
      kind: "move_computer", destination: "", destination_machine: "local", account_id: "here", folder: "/local/path", changes: false,
    }));
  });
  it("ignores an account error from a previous destination", async () => {
    let reject!: (error: Error) => void;
    vi.mocked(accountFiltersView).mockImplementationOnce(() => new Promise((_, no) => { reject = no; }));
    mount();
    choose("switch-computer", "target");
    choose("switch-computer", "source");
    reject(new Error("stale failure"));
    await vi.waitFor(() => expect(move().disabled).toBe(false));
    expect(document.body.textContent).not.toContain("stale failure");
    expect(document.body.textContent).toContain("Current account");
    expect(accountFiltersView).toHaveBeenCalledTimes(1);
  });
  it.each(["working", "kimi"])("keeps local Switch while disabling moves for %s", async reason => {
    const session = catalog.rows.source;
    const before = session.status;
    try {
      if (reason === "working") session.status = "working";
      mount({ cmd: reason === "kimi" ? "kimi" : "codex" });
      field("switch-computer").click();
      expect(document.querySelector('[data-value="mirror"]')).toBeNull();
      for (const host of ["target", "offline"]) {
        const option = document.querySelector<HTMLElement>(`[data-value="${host}"]`)!;
        expect(option.getAttribute("aria-disabled")).toBe("true");
        option.click();
      }
      expect(field("switch-computer").textContent).toBe("source");
      expect(accountFiltersView).not.toHaveBeenCalled();
      expect(move().textContent?.trim()).toBe("Switch");
    } finally { session.status = before; }
  });
});
