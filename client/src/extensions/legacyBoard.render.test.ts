// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import studio from "../../../crates/extension-contract/examples/studio.json";
import { BoardScreen, BoardTab } from "../ui/screens/ExtensionBoard";
import { TeamHandoffs } from "../ui/screens/TeamHandoff";
import * as navigation from "../store/taskNavigation";
import { applyMachines } from "../store/machines";
import { machineMeta } from "../store/testing";
import { emptyBatch } from "../types";
import * as ui from "../store/ui";
import * as visibility from "../store/visibility";
import type { Session } from "../ui/sessions/types";
import { requiredMinor } from "./packageContracts";
import { boardWorkflow, checkPreview, packages, type InstalledPackage, type PackageManifest } from "./packages";
import { checkHandoff, type Handoff } from "./teamHandoff";

const native = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({
  ...await original<typeof import("@tauri-apps/api/core")>(), invoke: native,
}));

const writer = "10000000-1111-4444-aaaa-000000000001";
const reviewer = "20000000-1111-4444-aaaa-000000000002";
const manifest = studio as PackageManifest;
const workflow = boardWorkflow(manifest)!;
const boardEngine = (pkg: PackageManifest) => pkg.contributes.find(c => c.query === "board.tasks/1")?.engine;
const engine = boardEngine(manifest)!;
const installed: InstalledPackage = { source: "local", manifest, previous: null, enabled: true, digest: "6".repeat(64) };
const provider = { id: manifest.id, digest: installed.digest, packageRevision: 7 };
const button = (label: string) => [...document.querySelectorAll("button")].find(b => b.textContent === label)!;
const settle = async () => { for (let i = 0; i < 15; i++) await Promise.resolve(); };
let unmount: (() => void) | undefined;

async function mount(component = BoardScreen) {
  const host = document.body.appendChild(document.createElement("div"));
  unmount = render(() => createComponent(component, {}), host);
  await settle();
  return host;
}

afterEach(() => {
  unmount?.();
  unmount = undefined;
  document.body.replaceChildren();
  native.mockReset();
  vi.restoreAllMocks();
});

it("validates host-owned engine descriptors and their slot contract before presenting an install", () => {
  expect(checkPreview(installed)).toBe(installed);
  expect(requiredMinor(manifest, { slot: "workspace.page/1", minor: 2, queries: [] })).toBe(2);
  for (const patch of [
    { views: [] }, { views: [engine.views[0], engine.views[0]] }, { roles: ["developer"] },
    ...["priority:", "priority:random", "priority:chain,chain", "priority:rework,unblocks,chain,review"].map(strategy => ({ strategy })),
    ...[{ title: "Invisible\u3164" }, { title: "Я".repeat(21) }, { title: "<form>" }, { src: "run" }, { kind: "page" }]
      .map(extra => ({ views: [{ ...engine.views[0], ...extra }] })),
  ]) {
    const item = structuredClone(installed);
    Object.assign(boardEngine(item.manifest)!, patch);
    expect(() => checkPreview(item)).toThrow();
  }
});

it.each(["page", "tab"])("uses only the board on a legacy package's %s", async scope => {
  vi.spyOn(packages, "snapshot").mockReturnValue({ revision: 7, packages: [installed] });
  vi.spyOn(visibility, "pageHidden").mockReturnValue(false);
  vi.spyOn(ui, "selected").mockReturnValue({ computer: "local", conversationId: reviewer } as Session);
  applyMachines({ ...emptyBatch(), machines: [{ computer: "local", machine: machineMeta("fixture", {}, { machine_id: writer }) }] });
  native.mockImplementation(async (name, { text }) => {
    const input = JSON.parse(text);
    if (name !== "extension_board" || !["list", "members"].includes(input.action)) throw "invalid";
    return { ...input, apiVersion: 1, kind: "zerus-board", revision: 5, protected: true, actor: "owner",
      role: "owner", epoch: "a".repeat(64), workflow, tasks: [], members: [] };
  });
  const host = await mount(scope === "tab" ? BoardTab : BoardScreen);
  expect(button("Board access")).toBeTruthy();
  expect(button("New task")).toBeTruthy();
  if (scope === "tab") expect(button("Open full board")).toBeTruthy();
  for (const view of engine.views) expect(button(view.title)).toBeUndefined();
  button("New task").click(); await settle();
  expect(host.querySelector(".xb-workflow")?.textContent).toContain("Workflow for new tasks");
  expect(host.textContent).not.toContain("Automatic assignment");
  expect(native.mock.calls.map(([name, args]) => [name, JSON.parse(args.text).action])).toEqual(scope === "tab"
    ? [["extension_board", "list"]] : [["extension_board", "list"], ["extension_board", "members"]]);
  const request = JSON.parse(native.mock.calls[0][1].text);
  expect(request).toMatchObject({ ...provider, action: "list", api: scope === "tab" ? "board.assigned/1" : "board.tasks/1" });
});

const queued: Handoff = {
  status: "queued", requestId: writer, title: "Verify stage order",
  source: { ...provider, revision: 5, epoch: "a".repeat(64), task: "check", memberId: reviewer,
    attempt: 2, stage: 1, round: 1, project: "example-project", team: "30000000-1111-4444-aaaa-000000000003" },
};

it("opens existing task receipts without checking progress, sending or sharing", async () => {
  const open = vi.spyOn(navigation, "openTasks").mockImplementation(() => {});
  native.mockResolvedValueOnce({ items: [queued, { ...queued, requestId: reviewer, status: "created" }] });
  const host = await mount(TeamHandoffs);
  expect(host.querySelectorAll(".th-result button")).toHaveLength(2);
  expect(button("Check result")).toBeUndefined();
  expect(button("Share team status…")).toBeUndefined();
  expect(button("Check team progress")).toBeUndefined();
  button("Open in Tasks").click();
  expect(open).toHaveBeenCalledWith(queued.source.project, undefined, queued.requestId);
  await expect(checkHandoff(queued)).rejects.toBe("invalid");
  expect(native.mock.calls).toEqual([["extension_team_handoff", { request: { op: "history" } }]]);
});

it("refuses a result for another attempt and keeps the original unconfirmed", async () => {
  native.mockResolvedValueOnce({ items: [{ ...queued, status: "unknown" }] })
    .mockResolvedValueOnce({ ...queued, source: { ...queued.source, attempt: 3 } });
  const host = await mount(TeamHandoffs);
  button("Check result").click(); await settle();
  expect(host.textContent).toContain("Could not check the original request.");
  expect(button("Open in Tasks")).toBeUndefined();
  expect(button("Check result")).toBeTruthy();
  expect(native.mock.calls[1]).toEqual(["extension_team_handoff", { request: { op: "check", requestId: writer } }]);
});

it("exports locally without a package or loaded handoffs, keeps cancellation quiet, and reports only verified counts", async () => {
  let cancel!: (value: null) => void;
  const pending = new Promise<null>(resolve => { cancel = resolve; });
  native.mockRejectedValueOnce("busy").mockReturnValueOnce(pending)
    .mockResolvedValueOnce({ boards: 3, events: 17, handoffs: 0 })
    .mockRejectedValueOnce("private path")
    .mockResolvedValueOnce({ boards: 1, events: -1, handoffs: 2 });
  const host = await mount(TeamHandoffs);
  const panel = host.querySelector(".th-export")!;
  expect(host.textContent).toContain("Could not read team handoffs.");
  const old = button("Export history…");
  old.click(); old.click();
  expect(button("Exporting…").disabled).toBe(true);
  expect(native.mock.calls.slice(1)).toEqual([["extension_planner_export"]]);
  cancel(null); await settle();
  expect(panel.querySelector('[role="alert"], [role="status"]')).toBeNull();
  button("Export history…").click(); await settle();
  const saved = panel.querySelector('[role="status"]')!.textContent;
  expect(saved).toContain("Boards 3");
  expect(saved).toContain("Events 17");
  expect(saved).toContain("Team handoffs 0");
  for (let i = 0; i < 2; i++) {
    button("Export history…").click(); await settle();
    expect(panel.querySelector('[role="status"]')).toBeNull();
    expect(panel.querySelector('[role="alert"]')!.textContent).toContain("Could not export planner history");
    expect(host.textContent).not.toContain("private path");
  }
  expect(native.mock.calls.slice(1)).toEqual(Array(4).fill(["extension_planner_export"]));
  unmount?.(); unmount = undefined;
  old.click();
  expect(native).toHaveBeenCalledTimes(5);
});
