// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import groups from "../../extensions/examples/activity-groups.json";
import { packages, type PackageManifest } from "../../extensions/packages";
import { settingsReady } from "../../store/settings";
import { SavedActivityReport } from "./SavedActivityReport";

const host = document.createElement("div");
const digest = "f".repeat(64);
const token = "b".repeat(64);
const selection = { name: "codex/example", session_id: "s", run_id: "r", conversation_id: "c" };
const idle = { schema: 2, scope: "retained_activity", status: "idle", token: "idle" };
const paused = {
  ...idle, token, package_digest: digest, status: "paused", reason: "interrupted", rows: 256, pages: 2,
  partial: false, malformed: 0, oversized: 0, excluded: 0, groups: { messages: 35, tools: 210, errors: 8 }, ungrouped: 3,
};
const button = (label: string) => [...host.querySelectorAll("button")].find(b => b.textContent === label);
const click = (label: string) => button(label)!.click();
const wait = (text: string) => vi.waitFor(() => expect(host.textContent).toContain(text));
let dispose: (() => void) | undefined;

beforeEach(async () => { await settingsReady; document.body.append(host); });
afterEach(() => {
  dispose?.();
  host.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function mount() {
  const invoke = vi.fn();
  const [selected, select] = createSignal(selection);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  vi.spyOn(packages, "saving").mockReturnValue(false);
  vi.spyOn(packages, "snapshot").mockReturnValue({
    revision: 1, packages: [{ manifest: groups as PackageManifest, source: "local", digest, enabled: true, previous: null }],
  });
  dispose = render(() => createComponent(SavedActivityReport, {
    id: groups.id, kind: "groups", get selection() { return selected(); },
  }), host);
  host.querySelector("details")!.open = true;
  return { invoke, select };
}

it("starts from an explicit idle inspection and resumes an interrupted report", async () => {
  const { invoke } = mount();
  expect(invoke).not.toHaveBeenCalled();
  expect(button("Start report")).toBeUndefined();
  invoke.mockResolvedValueOnce(idle).mockResolvedValueOnce(paused)
    .mockResolvedValueOnce({ ...paused, status: "complete", reason: null, token: "c".repeat(64) });
  click("Check saved report");
  await wait("Start report");
  click("Start report");
  await wait("Interrupted");
  expect(host.textContent).toContain("Entries read: 256, pages: 2");
  expect(host.querySelectorAll("dd")[1].textContent).toBe("210");
  click("Resume report");
  await wait("End of retained history");
  expect(button("Resume report")).toBeUndefined();
  expect(invoke.mock.calls.map(([cmd, { request }]) => [cmd, request.action, request.token])).toEqual([
    ["extension_activity_job", "inspect", undefined], ["extension_activity_job", "start", "idle"],
    ["extension_activity_job", "resume", token],
  ]);
});

it("requires a fresh confirmation for each replacement and keeps foreign results private", async () => {
  const { invoke, select } = mount();
  const other = { ...idle, status: "other", token, active: false };
  invoke.mockResolvedValueOnce({ ...other, active: true }).mockResolvedValueOnce(other)
    .mockResolvedValueOnce(other).mockRejectedValueOnce("stale");
  click("Check saved report");
  await wait("Another report is running");
  expect(button("New report…")).toBeUndefined();
  expect(button("Pause report")).toBeUndefined();
  click("Refresh report");
  await wait("A different report");
  expect(host.querySelector("dd")).toBeNull();
  expect(host.textContent).not.toContain(token);
  click("New report…");
  click("Cancel");
  click("New report…");
  select({ ...selection, run_id: "next" });
  expect(button("Replace and start")).toBeUndefined();
  expect(invoke).toHaveBeenCalledTimes(2);
  click("Check saved report");
  await wait("New report…");
  click("New report…");
  click("Replace and start");
  await wait("The report or its source changed");
  expect(button("Replace and start")).toBeUndefined();
  expect(button("Check saved report")).toBeDefined();
  expect(invoke.mock.calls[3][1].request).toMatchObject({ action: "start", token, run_id: "next" });
});

it("pauses an inspected worker and clears the display on close without resuming", async () => {
  const { invoke } = mount();
  invoke.mockResolvedValueOnce({ ...paused, status: "running", reason: null })
    .mockResolvedValueOnce({ ...paused, status: "pausing", reason: null });
  click("Check saved report");
  await wait("Pause report");
  click("Pause report");
  await wait("Pausing at a saved position");
  expect(button("Pause report")).toBeUndefined();
  const section = host.querySelector("details")!;
  section.open = false;
  section.dispatchEvent(new Event("toggle"));
  expect(host.querySelector("dd")).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(2);
});
