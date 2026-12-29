// @vitest-environment happy-dom
import { createRoot, createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import outcomes from "../../../crates/extension-contract/examples/tool-outcomes.json";
import groups from "./examples/activity-groups.json";
import activity from "./examples/activity.json";
import inspector from "./examples/inspector.json";
import { packages, type InstalledPackage, type PackageManifest, type PackageSnapshot } from "./packages";
import { createRetainedReport, type RetainedSelection } from "./retainedActivity";

const selected: RetainedSelection = {
  name: "codex/example", session_id: "session-a", run_id: "run-a", conversation_id: "conversation-a",
};
const digest = "a".repeat(64);
const installed: InstalledPackage = {
  manifest: groups as PackageManifest, enabled: true, source: "local", previous: null, digest,
};
const snapshot: PackageSnapshot = { revision: 3, packages: [installed] };
const first = {
  schema: 2, scope: "retained_activity", package_digest: digest, checkpoint: "next",
  rows: 8, malformed: 1, oversized: 1, excluded: 1, partial: true,
  groups: { messages: 2, tools: 1, errors: 1 }, ungrouped: 1,
};
const last = {
  ...first, rows: 4, malformed: 0, oversized: 0, excluded: 1, partial: false,
  groups: { messages: 1, tools: 0, errors: 2 }, ungrouped: 0, checkpoint: null,
};
const cleanup: (() => void)[] = [];
afterEach(() => {
  cleanup.splice(0).forEach(dispose => dispose());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function setup(desktop = true) {
  const invoke = vi.fn();
  if (desktop) vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const [selection, select] = createSignal<RetainedSelection | undefined>(selected);
  const [id, choose] = createSignal(groups.id);
  const [state, update] = createSignal<PackageSnapshot | undefined>(snapshot);
  const [saving, save] = createSignal(false);
  vi.spyOn(packages, "snapshot").mockImplementation(state);
  vi.spyOn(packages, "saving").mockImplementation(saving);
  const use = vi.spyOn(packages, "use");
  return createRoot(dispose => {
    cleanup.push(dispose);
    const report = createRetainedReport(selection, id);
    return { report, invoke, use, select, choose, update, save, dispose };
  });
}

it("reads one page per click, keeps a stable scope and stops at completion", async () => {
  const { report, invoke, use, select, update } = setup();
  expect(report.available()).toBe(true);
  expect(report.more()).toBe(false);
  expect(report.totals()).toBeUndefined();
  expect(invoke).not.toHaveBeenCalled();
  expect(use).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce(first).mockResolvedValueOnce(last);
  const reading = report.read();
  expect(report.busy()).toBe(true);
  select({ ...selected });
  update({ ...snapshot });
  await Promise.all([reading, report.read()]);
  expect(invoke).toHaveBeenCalledOnce();
  const request = { ...selected, revision: 3, id: groups.id, digest, checkpoint: null };
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual(["extension_activity_page", { request }]);
  expect(report.totals()?.rows).toBe(8);
  expect(report.more()).toBe(true);
  select({ ...selected });
  await report.read();
  expect(invoke.mock.calls[1][1]).toEqual({ request: { ...request, checkpoint: "next" } });
  expect(report.totals()).toEqual({
    rows: 12, malformed: 1, oversized: 1, excluded: 2, partial: true,
    groups: { messages: 3, tools: 1, errors: 3 }, ungrouped: 1,
  });
  expect(report.more()).toBe(false);
  await report.read();
  expect(invoke).toHaveBeenCalledTimes(2);
  report.reset();
  expect(report.totals()).toBeUndefined();
  invoke.mockResolvedValueOnce(last);
  await report.read();
  expect(invoke.mock.calls[2][1]).toEqual({ request });
  expect(report.totals()?.partial).toBe(false);
});

it("supports fixed and mixed projections and validates each partition independently", async () => {
  const { report, invoke, choose, update } = setup();
  const breakdown = { prompts: 1, replies: 1, tools: 2, other: 1 };
  choose(activity.id);
  update({ revision: 4, packages: [{ ...installed, manifest: activity as PackageManifest }] });
  const fixed = { ...first, breakdown, checkpoint: null };
  const { groups: _, ungrouped: __, ...only } = fixed;
  invoke.mockResolvedValueOnce(only);
  await report.read();
  expect(report.totals()).toEqual({ rows: 8, malformed: 1, oversized: 1, excluded: 1, partial: true, breakdown });

  const manifest = {
    ...groups, requires: { extensions: 1, features: [...groups.requires.features, "activity.breakdown/1"] },
    contributes: [...groups.contributes, ...activity.contributes], permissions: [...groups.permissions, ...activity.permissions],
  } as PackageManifest;
  choose(groups.id);
  update({ revision: 5, packages: [{ ...installed, manifest }] });
  expect(report.totals()).toBeUndefined();
  invoke.mockResolvedValueOnce({ ...first, breakdown }).mockResolvedValueOnce(fixed);
  await report.read();
  await report.read();
  expect(report.totals()?.breakdown).toEqual({ prompts: 2, replies: 2, tools: 4, other: 2 });
  expect(report.totals()?.groups).toEqual({ messages: 4, tools: 2, errors: 2 });
  report.reset();
  invoke.mockResolvedValueOnce({ ...fixed, breakdown: { ...breakdown, tools: 3 } });
  await report.read();
  expect(report.totals()).toBeUndefined();
  expect(report.error()).toBe("unavailable");
});

it("forwards opaque native positions exactly and keeps only the declared session identifiers", async () => {
  const { report, invoke, select } = setup();
  const row = { ...selected, extra: "private metadata" };
  select(row);
  const checkpoint = '{"after":9007199254740993,"next":9007199254740994,"through":9007199254740999,"stamp":"' + digest + '"}';
  invoke.mockResolvedValueOnce({ ...first, rows: 1024, ungrouped: 1017, checkpoint }).mockResolvedValueOnce(last);
  await report.read();
  expect(report.totals()?.rows).toBe(1024);
  await report.read();
  expect(invoke.mock.calls[1][1]).toEqual({ request: { ...selected, revision: 3, id: groups.id, digest, checkpoint } });
  expect(report.totals()?.rows).toBe(1028);
});

it("does not read absent, disabled, unrelated or ungranted packages or an incomplete selection", async () => {
  const { report, invoke, update, choose, select, save } = setup();
  for (const patch of [
    { enabled: false }, { digest: "bad" }, { manifest: inspector as PackageManifest },
    { manifest: { ...installed.manifest, permissions: [] } },
  ]) {
    choose(patch.manifest?.id ?? groups.id);
    update({ revision: 3, packages: [{ ...installed, ...patch }] });
    expect(report.available()).toBe(false);
    await report.read();
  }
  update(undefined);
  await report.read();
  update({ ...snapshot, revision: 0 });
  await report.read();
  update(snapshot);
  save(true);
  await report.read();
  save(false);
  select({ ...selected, session_id: "" });
  await report.read();
  select({ ...selected, name: "untrusted\n" });
  await report.read();
  select(undefined);
  await report.read();
  expect(invoke).not.toHaveBeenCalled();
});

it("does not offer retained reads outside the desktop app", async () => {
  const { report, invoke } = setup(false);
  expect(report.available()).toBe(false);
  await report.read();
  expect(invoke).not.toHaveBeenCalled();
  expect(report.error()).toBeUndefined();
});

it("keeps the fixed percentage display behind the original activity groups grant", async () => {
  const { report, invoke, update, choose } = setup();
  const manifest = outcomes as PackageManifest;
  choose(manifest.id);
  for (const permissions of [[], ["activity.breakdown.render/1"]]) {
    update({ revision: 4, packages: [{ ...installed, manifest: { ...manifest, permissions } }] });
    expect(report.available()).toBe(false);
    await report.read();
  }
  expect(invoke).not.toHaveBeenCalled();
  update({ revision: 5, packages: [{ ...installed, manifest }] });
  expect(report.available()).toBe(true);
  const page = { ...last, groups: { successes: 2, failures: 1 } };
  invoke.mockResolvedValueOnce(page);
  await report.read();
  expect(report.totals()?.outcomes).toEqual({ successful: 2, failed: 1 });

  const counts = structuredClone(manifest);
  const contribution = counts.contributes[0];
  if (contribution.query !== "activity.groups/1") throw Error("Expected grouping rules");
  contribution.rules.display = "counts";
  update({ revision: 6, packages: [{ ...installed, manifest: counts }] });
  invoke.mockResolvedValueOnce(page);
  await report.read();
  expect(report.totals()?.groups).toEqual(page.groups);
  expect(report.totals()?.outcomes).toBeUndefined();
});

it("invalidates old answers across identity changes, package changes, reset and disposal", async () => {
  const { report, invoke, update, select, choose, dispose } = setup();
  for (const change of [
    () => select(undefined),
    ...Object.keys(selected).map(field => () => select({ ...selected, [field]: "changed" })),
    () => choose("another.id"),
    () => update({ revision: 4, packages: [installed] }),
    () => update({ ...snapshot, packages: [{ ...installed, digest: "f".repeat(64) }] }),
    () => update({ ...snapshot, packages: [{ ...installed, enabled: false }] }),
    () => update(undefined), report.reset,
  ]) {
    invoke.mockResolvedValueOnce(first);
    await report.read();
    let finish!: (value: unknown) => void;
    invoke.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    const late = report.read();
    change();
    expect(report.busy()).toBe(false);
    expect(report.totals()).toBeUndefined();
    expect(report.more()).toBe(false);
    select(selected);
    choose(groups.id);
    update(snapshot);
    finish(last);
    await late;
    expect(report.totals()).toBeUndefined();
    expect(report.error()).toBeUndefined();
  }
  invoke.mockRejectedValueOnce("stale");
  const pending = report.read();
  dispose();
  await pending;
  expect(report.available()).toBe(false);
  expect(report.error()).toBeUndefined();
});

it("retries a busy page from its checkpoint and clears stale or unexpected outcomes without exposing text", async () => {
  const { report, invoke } = setup();
  invoke.mockResolvedValueOnce(first).mockRejectedValueOnce("busy").mockResolvedValueOnce(last);
  await report.read();
  await report.read();
  expect(report.error()).toBe("busy");
  expect(report.totals()?.rows).toBe(8);
  expect(report.more()).toBe(true);
  await report.read();
  expect(invoke.mock.calls[2][1]).toEqual(invoke.mock.calls[1][1]);
  expect(report.totals()?.rows).toBe(12);
  for (const reason of ["stale", "unsupported", "unavailable", "private diagnostic"]) {
    report.reset();
    invoke.mockResolvedValueOnce(first).mockRejectedValueOnce(reason);
    await report.read();
    await report.read();
    expect(report.error()).toBe(reason === "private diagnostic" ? "unavailable" : reason);
    expect(report.totals()).toBeUndefined();
    expect(report.more()).toBe(false);
  }
});

it("ignores an earlier error even after a fresh read of the same selection completes", async () => {
  const { report, invoke } = setup();
  let fail!: (reason: string) => void;
  invoke.mockReturnValueOnce(new Promise((_, reject) => { fail = reject; })).mockResolvedValueOnce(last);
  const old = report.read();
  report.reset();
  await report.read();
  fail("stale");
  await old;
  expect(report.totals()?.rows).toBe(last.rows);
  expect(report.error()).toBeUndefined();
  expect(report.busy()).toBe(false);
});

it("rejects malformed or repeated pages atomically, retaining no stale totals", async () => {
  const { report, invoke } = setup();
  for (const patch of [
    { schema: 1 }, { scope: "other" }, { package_digest: "b".repeat(64) }, { counts: {} },
    { rows: 1025, ungrouped: 1021 }, { malformed: -1 }, { oversized: 0.5 }, { partial: true }, { excluded: 5 },
    { ungrouped: 2 }, { groups: { messages: 1, tools: 0, errors: 2, extra: 0 } },
    { groups: { messages: 1, errors: 2 } }, { groups: { messages: 1, errors: 3, tools: -1 } },
    { checkpoint: "next" }, { checkpoint: {} }, { checkpoint: "" }, { checkpoint: "a".repeat(513) },
    { checkpoint: "я".repeat(257) }, { rows: 0, excluded: 0, groups: { messages: 0, tools: 0, errors: 0 } },
    { rows: 0, excluded: 0, groups: { messages: 0, tools: 0, errors: 0 }, checkpoint: "still-more" },
  ]) {
    invoke.mockResolvedValueOnce(first).mockResolvedValueOnce({ ...last, ...patch });
    await report.read();
    await report.read();
    expect(report.totals(), JSON.stringify(patch)).toBeUndefined();
    expect(report.error()).toBe("unavailable");
    expect(report.more()).toBe(false);
  }
});
