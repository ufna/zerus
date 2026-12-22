// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { emptyUsage } from "../../types";
import type { ActionRow } from "./actions-ui";

vi.mock("../../store/actions", () => ({ notify: vi.fn(), perform: vi.fn() }));
vi.mock("../../store/ui", () => ({ now: () => 1_000_020 }));
vi.mock("../../store/catalog", () => ({
  catalog: { rows: { source: { accountId: "native-codex" } }, computers: { source: {}, target: {}, offline: {}, mirror: {} } },
  computerConnected: (host: string) => host !== "offline", agentKind: (agent: string) => agent,
}));
vi.mock("../../store/machines", () => ({
  machineCards: { source: { machine_id: "a" }, mirror: { machine_id: "a" }, target: { machine_id: "b" }, offline: { machine_id: "c" } },
}));
vi.mock("../../bridge", () => ({ accountFiltersView: vi.fn() }));
vi.mock("../components/FolderBrowser", () => ({ FolderBrowserDialog: () => null }));
vi.mock("../../i18n", () => ({
  trNoop: (text: string) => text,
  tr: (text: string, ...args: string[]) => args.reduce((out, arg, i) => out.replace(`%${i + 1}`, arg), text),
}));
import MoveComputerDialog from "./MoveComputerDialog";
import { perform } from "../../store/actions";
import { accountFiltersView } from "../../bridge";

const member = (host: string, id: string, state = "ready") => ({
  key: host + id, host, id, label: id, provider: "codex", online: true, installed: true, auth_revision: id + "-rev",
  usage: emptyUsage("codex"), state,
});
let dispose: (() => void) | undefined;
afterEach(() => { dispose?.(); document.body.replaceChildren(); vi.clearAllMocks(); });
const field = (id: string) => document.getElementById(id) as HTMLInputElement;
const move = () => document.querySelector<HTMLButtonElement>('[type="submit"]')!;
async function open(same = true) {
  vi.mocked(accountFiltersView).mockResolvedValueOnce({ accounts: [
    { key: same ? "account:codex\nid:verified" : "profile:unknown", members: [member("source", "native-codex"), member("target", "work")] },
    { key: "profile:local", members: [member("target", "native-codex")] },
    { key: "profile:out", members: [member("target", "out", "signed-out")] },
  ] } as never);
  const row = { key: "source", computer: "source", cmd: "codex", name: "codex/project/review", state: "running" } as ActionRow;
  dispose = render(() => createComponent(MoveComputerDialog, { row, close: vi.fn() }), document.body);
  await vi.waitFor(() => expect(field("move-account-0")).toBeTruthy());
  expect(move().disabled).toBe(true);
  field("move-path").value = "/work/target";
  field("move-path").dispatchEvent(new Event("input", { bubbles: true }));
}

describe("Move to another computer", () => {
  it("uses the matching login on a different profile and sends a history-only move by default", async () => {
    await open();
    expect(accountFiltersView).toHaveBeenCalledWith(true, ["source", "target"]);
    expect(field("move-account-0").textContent).toContain("Same account");
    expect(field("move-account-0").getAttribute("aria-selected")).toBe("true");
    expect(field("move-account-2").getAttribute("aria-disabled")).toBe("true");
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
    field("move-account-2").click();
    expect(move().disabled).toBe(true);
    field("move-account-0").click();
    field("move-mode").click();
    document.querySelectorAll<HTMLElement>('[role="option"]').forEach(el => { if (el.textContent === "Include Git changes") el.click(); });
    expect(document.body.textContent).toContain("detached worktree");
    move().click();
    expect(perform).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ changes: true, account_id: "native-codex" }));
  });
});
