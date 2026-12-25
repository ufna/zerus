// @vitest-environment happy-dom
// Root published phase + planned-task writers -> core model and batch -> pane.
import { afterEach, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { PhasePane } from "./PhasePane";
import { setExtensionEnabled } from "../../extensions/registry";
import { settingsReady } from "../../store/settings";
import { teams, type TeamView } from "../../store/teams";
import publication from "./fixtures/phase-publication.json";
import data from "../../../core/src/teams/fixtures/observed-phase-view.json";
import reworkViews from "../../../core/src/teams/fixtures/observed-rework-views.json";
const calls: { command: string; args: unknown }[] = [];
let observedLease = 1;
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<typeof import("@tauri-apps/api/core")>()), isTauri: () => false, invoke: async (command: string, args: unknown) => { calls.push({ command, args }); return observedLease; } }));
let dispose: (() => void) | undefined;
afterEach(async () => { dispose?.(); await Promise.resolve(); await Promise.resolve(); document.body.replaceChildren(); calls.length = 0; });
it("opens recorded observations from the actual published phase without sending an action", async () => {
  const view = structuredClone(data) as unknown as TeamView;
  observedLease = view.plan!.observed!.epoch;
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(PhasePane, { view, busy: false, follow: vi.fn().mockResolvedValue(view.plan!.epoch) }), host);
  await vi.waitFor(() => expect(host.querySelector("[data-observed-panel]")).not.toBeNull());
  expect(calls).toHaveLength(0);
  (host.querySelector("[data-observed-panel] > button") as HTMLButtonElement).click();
  await vi.waitFor(() => expect(host.querySelectorAll("[data-observed-fact]")).toHaveLength(2));
  expect(calls).toEqual([{ command: "teams_observed", args: { team: view.bar.id, phase: 1, node: null, windowMs: 86_400_000, enabled: true, expectedEpoch: null } }]);
  expect(host.textContent).toContain("Implementation time is unavailable");
  expect(view.plan!.observed!.page.rows.every((r) => r.key.publication === null && r.implementation_observed_ms === null)).toBe(true);
});

it("retires only the optional reader and rejects a previous page on reactivation", async () => {
  await settingsReady;
  await setExtensionEnabled("teams.observed-timing", false);
  const view = structuredClone(data) as unknown as TeamView;
  const first = observedLease = view.plan!.observed!.epoch;
  const follow = vi.fn().mockResolvedValue(view.plan!.epoch);
  const host = document.createElement("div"); document.body.append(host);
  const panel = () => host.querySelector<HTMLButtonElement>("[data-observed-panel] > button");
  try {
    dispose = render(() => createComponent(PhasePane, { view, busy: false, follow }), host);
    await vi.waitFor(() => expect(host.querySelector(".phase-header button")).toBeTruthy());
    const editor = host.querySelector(".phase-header button");
    const phaseReads = follow.mock.calls.length;
    expect(panel()).toBeNull();
    expect(calls).toHaveLength(0);
    await setExtensionEnabled("teams.observed-timing", true);
    await vi.waitFor(() => expect(panel()).toBeTruthy());
    expect(calls).toHaveLength(0);
    panel()!.click();
    await vi.waitFor(() => expect(host.querySelectorAll("[data-observed-fact]")).toHaveLength(2));
    await setExtensionEnabled("teams.observed-timing", false);
    expect(panel()).toBeNull();
    expect(calls).toHaveLength(2);
    expect(calls[1]).toMatchObject({ command: "teams_observed", args: { enabled: false, expectedEpoch: first } });
    observedLease++;
    await setExtensionEnabled("teams.observed-timing", true);
    await vi.waitFor(() => expect(panel()).toBeTruthy());
    expect(panel()!.getAttribute("aria-expanded")).toBe("false");
    panel()!.click();
    await Promise.resolve();
    expect(host.querySelector("[data-observed-fact]")).toBeNull();
    expect(host.querySelector(".phase-header button")).toBe(editor);
    expect(follow).toHaveBeenCalledTimes(phaseReads);
    expect(calls.map(c => c.command)).toEqual(Array(3).fill("teams_observed"));
  } finally { await setExtensionEnabled("teams.observed-timing", true); }
});

it("keeps the person's pending decision and text bound to the reviewed draft", async () => {
  await settingsReady;
  const view = structuredClone(publication.revised.team) as unknown as TeamView;
  const host = document.createElement("div"); document.body.append(host);
  const run = vi.spyOn(teams, "run").mockResolvedValue({ outcome: "done", receipt: {}, request_id: "fixture-request" });
  try {
    dispose = render(() => createComponent(PhasePane, { view, busy: false, follow: vi.fn().mockResolvedValue(view.plan!.epoch) }), host);
    await vi.waitFor(() => expect(host.querySelector("[data-phase-reject]")).toBeTruthy());
    host.querySelector<HTMLButtonElement>("[data-phase-reject]")!.click();
    const field = host.querySelector<HTMLTextAreaElement>("dialog textarea")!;
    field.value = "Keep the original API.";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    await setExtensionEnabled("teams.observed-timing", false);
    expect(host.querySelector("[data-observed-panel]")).toBeNull();
    await setExtensionEnabled("teams.observed-timing", true);
    expect(host.querySelector("dialog textarea")).toBe(field);
    expect(run).not.toHaveBeenCalled();
    host.querySelector<HTMLButtonElement>("[data-phase-review-submit]")!.click();
    await vi.waitFor(() => expect(run).toHaveBeenCalledOnce());
    expect(run.mock.calls[0][0]).toMatchObject({
      expected_revision: view.plan!.draft!.revision,
      action: { kind: "reject_phase", phase: 1, generation: 2, comment: "Keep the original API." },
    });
  } finally { run.mockRestore(); await setExtensionEnabled("teams.observed-timing", true); }
});

it.each(["reserved", "published"] as const)("renders the actual admitted %s rework observation scope without original-membership inference", async (state) => {
  const view = structuredClone(reworkViews[state]) as unknown as TeamView;
  observedLease = view.plan!.observed!.epoch;
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(PhasePane, { view, busy: false, follow: vi.fn().mockResolvedValue(view.plan!.epoch) }), host);
  await vi.waitFor(() => expect(host.querySelector("[data-observed-panel]")).not.toBeNull());
  (host.querySelector("[data-observed-panel] > button") as HTMLButtonElement).click();
  await vi.waitFor(() => expect(host.querySelectorAll("[data-observed-fact]")).toHaveLength(2));
  expect(view.plan!.observed!.page.scope.publication!.id).toBe(view.plan!.draft!.publication!.id);
  expect(view.plan!.observed!.page.rows.every((row) => row.key.publication === null && row.implementation_observed_ms === null)).toBe(true);
  expect(host.textContent).toContain("Implementation time is unavailable");
  expect(calls.every((call) => call.command === "teams_observed")).toBe(true);
});
