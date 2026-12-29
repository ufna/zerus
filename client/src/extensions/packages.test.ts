// @vitest-environment happy-dom
import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import activity from "./examples/activity.json";
import grouped from "./examples/activity-groups.json";
import messageMix from "./examples/message-mix-widget.json";
import outcomes from "./examples/tool-outcomes-widget.json";
import { activityKinds } from "./activityRules";
import sample from "./examples/fleet-review.json";
import background from "./examples/background.json";
import inspector from "./examples/inspector.json";
import board from "../../../crates/extension-contract/examples/board.json";
import workflowBoard from "../../../crates/extension-contract/examples/workflow.json";
import {
  createPackages, isSlotMismatch, MAX_PACKAGE_BYTES, validPublisherKey,
  type CatalogProof, type PackageManifest, type PackagePort, type PackageSnapshot,
} from "./packages";
import { packageReference } from "./profilePackages";

const preview = { manifest: sample as PackageManifest, digest: "a".repeat(64) };
const item = { ...preview, enabled: true, source: "local" as const, previous: null };
const enabled = { revision: 1, packages: [item] };
const empty = { revision: 2, packages: [] };
const change = { revision: 1, action: "remove" as const, id: sample.id, current: preview.digest };
const disposals: (() => void)[] = [];
afterEach(() => disposals.splice(0).forEach(dispose => dispose()));

function setup(view?: Window) {
  let notify!: () => void;
  const off = vi.fn();
  const port = {
    supported: vi.fn(() => true),
    list: vi.fn<PackagePort["list"]>().mockResolvedValue(enabled),
    listen: vi.fn<PackagePort["listen"]>(async fn => { notify = fn; return off; }),
    change: vi.fn<PackagePort["change"]>().mockResolvedValue(empty),
    preview: vi.fn<PackagePort["preview"]>().mockResolvedValue(preview),
  };
  const store = createPackages(port, view);
  function mount() {
    return createRoot(dispose => {
      disposals.push(dispose);
      store.use();
      return dispose;
    });
  }
  return { port, store, mount, notify: () => notify(), off };
}

it("accepts host-rendered board surfaces and rejects crossed grants, bindings and commands", async () => {
  const { port, store } = setup();
  const inspect = (manifest: unknown) => {
    port.preview.mockResolvedValueOnce({ ...preview, manifest: manifest as PackageManifest });
    return store.preview(JSON.stringify(manifest));
  };
  await expect(inspect(board)).resolves.toEqual({ ...preview, manifest: board });
  await expect(inspect(workflowBoard)).resolves.toEqual({ ...preview, manifest: workflowBoard });
  const [page, tab] = board.contributes;
  const workflow = workflowBoard.contributes[0].workflow!;
  const [implement, verify] = workflow.stages;
  for (const patch of [null, { ...workflow, api: "board.workflow/2" }, { ...workflow, command: "accept" },
    ...[0, 9, 1.5, "1"].map(maxRounds => ({ ...workflow, maxRounds })),
    ...[[], [implement, implement], [verify, implement], [implement, { ...verify, priority: true }],
      [{ id: "bad-", onReturn: "bad-" }], Array.from({ length: 13 }, (_, i) => ({ id: "a" + i, onReturn: "a0" }))]
      .map(stages => ({ ...workflow, stages }))]) {
    await expect(inspect({ ...board, contributes: [{ ...page, workflow: patch }, tab] })).rejects.toBe("storage");
  }
  for (const [index, part] of board.contributes.entries()) {
    const single = { ...board, contributes: [part], permissions: [board.permissions[index]],
      requires: { extensions: 1, features: [part.slot, part.query] } };
    await expect(inspect(single)).resolves.toEqual({ ...preview, manifest: single });
    await expect(inspect({ ...single, permissions: ["tasks.read/1"] })).rejects.toBe("storage");
  }
  for (const patch of [{ slot: page.slot }, { query: page.query }, { command: "accept" }, { machine: "here" },
    { conversation: "elsewhere" }, { scope: "all" }, { rules: null }, { workflow }]) {
    await expect(inspect({ ...board, contributes: [page, { ...tab, ...patch }] })).rejects.toBe("storage");
  }
  expect(port.list).not.toHaveBeenCalled();
  expect(port.change).not.toHaveBeenCalled();
});

it("preserves absent requirements and validates ordered per-slot minimums without deciding compatibility", async () => {
  const { port, store } = setup();
  const original = JSON.stringify(sample);
  expect(JSON.stringify((await store.preview(original)).manifest)).toBe(original);
  const first = { slot: "overview.metric/1", minor: 1 }, second = { slot: "sessions.view/1", minor: 65535 };
  const source = {
    ...background, contributes: [...background.contributes, sample.contributes[1]],
    requires: { ...background.requires, features: [...background.requires.features, "overview.offline/1"] },
    permissions: [...background.permissions, "overview.offline.read/1"],
  };
  const withMinimum = (minimum: unknown) => ({
    ...preview, manifest: { ...source, requires: { ...source.requires, minimum } } as PackageManifest,
  });
  for (const minimum of [[first], [second], [first, second]]) {
    const result = withMinimum(minimum);
    port.preview.mockResolvedValueOnce(result);
    expect(await store.preview(JSON.stringify(result.manifest))).toStrictEqual(result);
  }
  for (const bad of [null, undefined, {}, [], [null], [first, first], [second, first], [first, second, first],
    [{ ...first, slot: "session.inspector/1" }], [{ ...first, slot: "overview.attention/1" }],
    [{ ...first, slot: "overview.metric/2" }], [{ ...first, extra: true }], [{ slot: first.slot }],
    ...[0, -1, 0.1, 65536, true, "1"].map(minor => [{ ...first, minor }]),
  ]) {
    const result = withMinimum(bad);
    port.preview.mockResolvedValueOnce(result);
    await expect(store.preview(JSON.stringify(result.manifest))).rejects.toBe("storage");
  }
  expect(port.list).not.toHaveBeenCalled();
  expect(port.change).not.toHaveBeenCalled();
});

it("recognizes only bounded native slot mismatches in preview errors", async () => {
  const { port, store } = setup();
  const reason = { slot: "session.inspector/1", required: 3, supported: 2 };
  port.preview.mockRejectedValueOnce(reason);
  await expect(store.preview("{}")).rejects.toBe(reason);
  expect(isSlotMismatch(reason)).toBe(true);
  for (const bad of [null, "incompatible", [], {}, { ...reason, extra: true }, { ...reason, slot: "unknown/1" },
    { ...reason, required: 0 }, { ...reason, required: 2 }, { ...reason, supported: -1 }, { ...reason, required: 65536 },
  ]) expect(isSlotMismatch(bad)).toBe(false);
  expect(port.list).not.toHaveBeenCalled();
});

it("keeps downgrade notices inert and validates each against its own current or rollback manifest", async () => {
  const { port, store, mount } = setup();
  const mismatch = { slot: "overview.metric/1", required: 1, supported: 0 };
  const incompatible = { ...mismatch, wasEnabled: true };
  const rollbackIncompatible = { slot: "session.inspector/1", required: 3, supported: 2 };
  const previous = { ...preview, digest: "b".repeat(64), manifest: {
    ...(inspector as PackageManifest), id: sample.id, version: "0.0.1",
  } };
  const disabled = { ...item, enabled: false, previous, incompatible, rollbackIncompatible };
  port.list.mockResolvedValue({ revision: 1, packages: [disabled] });
  mount();
  await vi.waitFor(() => expect(store.snapshot()?.packages).toStrictEqual([disabled]));
  const compatible = { ...item, previous, rollbackIncompatible };
  port.list.mockResolvedValue({ revision: 2, packages: [compatible] });
  await store.refresh();
  expect(store.snapshot()?.packages).toStrictEqual([compatible]);
  for (const patch of [
    { enabled: true }, { incompatible: undefined }, { incompatible: null }, { incompatible: mismatch },
    { incompatible: { ...incompatible, wasEnabled: 1 } }, { incompatible: { ...incompatible, extra: true } },
    { incompatible: { ...rollbackIncompatible, wasEnabled: false } }, { previous: null },
    { rollbackIncompatible: null }, { rollbackIncompatible: mismatch }, { rollbackIncompatible: incompatible },
    { rollbackIncompatible: { ...rollbackIncompatible, wasEnabled: false } },
    { previous: { ...previous, incompatible } }, { previous: { ...previous, rollbackIncompatible } },
    { boardAttached: "true" }, { board_key: "private" }, { boardKey: "private" },
    { previous: { ...previous, boardAttached: true } },
    ...[0, 1.5, 65536, "3"].map(required => ({ incompatible: { ...incompatible, required } })),
    ...[-1, 1, 2, null].map(supported => ({ incompatible: { ...incompatible, supported } })),
  ]) {
    port.list.mockResolvedValue({ revision: 3, packages: [{ ...disabled, ...patch }] } as PackageSnapshot);
    await store.refresh();
    expect(store.failed()).toBe(true);
    expect(store.snapshot()).toBeUndefined();
  }
  expect(port.change).not.toHaveBeenCalled();
});

it("shares the listener across readers, coalesces invalidations and discards an invalidated response", async () => {
  const { port, store, mount, notify, off } = setup();
  let resolve!: (p: PackageSnapshot) => void;
  port.list.mockReturnValueOnce(new Promise(r => resolve = r)).mockResolvedValue(empty);
  const a = mount(), b = mount();
  await vi.waitFor(() => expect(port.list).toHaveBeenCalledOnce());
  expect(store.diagnostics()).toMatchObject({ viewers: 2, subscribed: true, pending: 1, reads: 1 });
  for (let i = 0; i < 80; i++) notify();
  a();
  expect(off).not.toHaveBeenCalled();
  resolve(enabled);
  await Promise.resolve();
  expect(store.snapshot()).toBeUndefined();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(empty));
  expect(port.list).toHaveBeenCalledTimes(2);
  expect(port.listen).toHaveBeenCalledOnce();
  expect(store.diagnostics()).toMatchObject({ viewers: 1, subscribed: true, pending: 0, reads: 2 });
  b();
  expect(store.diagnostics()).toMatchObject({ viewers: 0, subscribed: false, pending: 0, reads: 2 });
  expect(off).toHaveBeenCalledOnce();
  expect(store.snapshot()).toBeUndefined();
  notify();
  expect(port.list).toHaveBeenCalledTimes(2);
});

it("releases a late subscription and never issues desktop reads in a browser", async () => {
  const { port, mount, off } = setup();
  mount()();
  port.supported.mockReturnValue(false);
  mount();
  await vi.waitFor(() => expect(off).toHaveBeenCalledOnce());
  expect(port.listen).toHaveBeenCalledOnce();
  expect(port.list).not.toHaveBeenCalled();
});

describe("out-of-process package changes", () => {
  const focus = () => window.dispatchEvent(new CustomEvent("focus", { detail: empty }));
  const visibility = () => document.dispatchEvent(new Event("visibilitychange"));
  const settle = () => vi.advanceTimersByTimeAsync(250);
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("coalesces focus and visibility for all viewers, even with a slow read", async () => {
    const { port, store, mount, notify, off } = setup(window);
    const first = mount(), last = mount();
    await settle();
    expect(store.snapshot()).toEqual(enabled);
    let finish!: (value: PackageSnapshot) => void;
    port.list.mockReturnValueOnce(new Promise(r => finish = r));
    for (let i = 0; i < 80; i++) { focus(); visibility(); }
    first();
    await settle();
    expect(port.list).toHaveBeenCalledTimes(2);
    expect(port.listen).toHaveBeenCalledOnce();
    expect(store.snapshot()).toEqual(enabled);
    expect(store.diagnostics().pending).toBe(1);
    port.list.mockResolvedValue({ ...empty, revision: 3 });
    focus();
    await settle();
    notify();
    expect(port.list).toHaveBeenCalledTimes(2);
    finish(empty);
    await settle();
    expect(store.snapshot()?.revision).toBe(3);
    expect(port.list).toHaveBeenCalledTimes(3);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(port.list).toHaveBeenCalledTimes(3);
    focus();
    last();
    await settle();
    focus();
    visibility();
    await settle();
    expect(port.list).toHaveBeenCalledTimes(3);
    expect(port.change).not.toHaveBeenCalled();
    expect(off).toHaveBeenCalledOnce();
  });

  it("skips a hidden page, refreshes on visibility alone and rejects an older reply", async () => {
    const { port, store, mount } = setup(window);
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    mount();
    await settle();
    focus();
    hidden.mockReturnValue(true);
    visibility();
    await settle();
    focus();
    await settle();
    expect(port.list).toHaveBeenCalledOnce();
    port.list.mockResolvedValueOnce(empty);
    hidden.mockReturnValue(false);
    visibility();
    await settle();
    expect(store.snapshot()).toEqual(empty);
    focus();
    await settle();
    expect(port.list).toHaveBeenCalledTimes(3);
    expect(store.snapshot()).toEqual(empty);
    await expect(store.change(change)).rejects.toBe("stale");
    expect(port.change).not.toHaveBeenCalled();
  });

  it("recovers a failed subscription on return and a failed read while still focused", async () => {
    const { port, store, mount, notify } = setup(window);
    port.listen.mockRejectedValueOnce("unavailable");
    mount();
    await settle();
    expect(store.failed()).toBe(true);
    expect(port.list).not.toHaveBeenCalled();
    focus();
    await settle();
    expect(store.failed()).toBe(false);
    expect(store.snapshot()).toEqual(enabled);
    port.list.mockRejectedValueOnce("storage");
    focus();
    await settle();
    expect(store.failed()).toBe(true);
    expect(store.snapshot()).toBeUndefined();
    expect(port.listen).toHaveBeenCalledTimes(2);
    port.list.mockResolvedValue(empty);
    await notify();
    await settle();
    expect(port.listen).toHaveBeenCalledTimes(2);
    expect(store.failed()).toBe(false);
    expect(store.snapshot()).toEqual(empty);
    expect(store.diagnostics().failures).toBe(2);
  });

  it("does not react to window events for a browser or a port without a window", async () => {
    const browser = setup(window), isolated = setup();
    browser.port.supported.mockReturnValue(false);
    browser.mount();
    isolated.mount();
    await settle();
    focus();
    visibility();
    await settle();
    expect(browser.port.list).not.toHaveBeenCalled();
    expect(isolated.port.list).toHaveBeenCalledOnce();
  });
});

it("never restores stale grants after a remount or an older read", async () => {
  const { port, store, mount, notify } = setup();
  let finish!: (p: PackageSnapshot) => void;
  port.change.mockReturnValueOnce(new Promise(r => finish = r));
  const leave = mount();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(enabled));
  const saving = store.change(change);
  await expect(store.change(change)).rejects.toBe("stale");
  leave();
  const newer = { ...empty, revision: 5 };
  port.list.mockResolvedValue(newer);
  mount();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(newer));
  finish({ ...enabled, revision: 3 });
  await saving;
  await vi.waitFor(() => expect(store.snapshot()).toEqual(newer));
  port.list.mockResolvedValue(enabled);
  await notify();
  expect(store.snapshot()).toEqual(newer);
  expect(port.change).toHaveBeenCalledOnce();
});

it("reconciles an unknown outcome without replaying the operation", async () => {
  const { port, store, mount } = setup();
  mount();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(enabled));
  port.list.mockResolvedValue(empty);
  port.change.mockRejectedValue(new Error("reply lost"));
  await expect(store.change(change)).rejects.toThrow("reply lost");
  await vi.waitFor(() => expect(store.snapshot()).toEqual(empty));
  expect(store.saving()).toBe(false);
  await expect(store.change(change)).rejects.toBe("stale");
  expect(port.change).toHaveBeenCalledOnce();
});

const publisherKey = "ab12".repeat(16);
it("keeps a publisher binding local, forwards proof for install and update, and treats a publisher refusal as final", async () => {
  const { port, store, mount } = setup();
  const bound = { ...item, enabled: false, publisherKey };
  port.list.mockResolvedValueOnce({ revision: 1, packages: [] });
  port.change.mockResolvedValueOnce({ revision: 2, packages: [bound] }).mockRejectedValueOnce("publisher");
  mount();
  await vi.waitFor(() => expect(store.snapshot()?.revision).toBe(1));
  const proof: CatalogProof = { publicKey: publisherKey, text: "original signed catalog" };
  const install = { action: "install" as const, id: sample.id, text: JSON.stringify(sample),
    revision: 1, digest: preview.digest, proof };
  await store.change(install);
  expect(port.change).toHaveBeenCalledWith(install);
  const local = store.snapshot()!.packages[0];
  expect(local).toEqual(bound);
  expect(local).not.toHaveProperty("proof");
  expect(packageReference(local)).toStrictEqual(packageReference(preview));
  expect(local.manifest).not.toHaveProperty("publisherKey");
  const update = { ...install, action: "update" as const, revision: 2, current: preview.digest,
    proof: { ...proof, publicKey: "c".repeat(64) } };
  await expect(store.change(update)).rejects.toBe("publisher");
  expect(port.change).toHaveBeenLastCalledWith(update);
  expect(store.saving()).toBe(false);
  expect(store.snapshot()?.packages).toEqual([bound]);
  expect(port.change).toHaveBeenCalledTimes(2);
  expect(port.listen).toHaveBeenCalledOnce();
  expect(port.list).toHaveBeenCalledOnce();
});

it("accepts only canonical public key text, leaving key validity to native verification", () => {
  expect(validPublisherKey(publisherKey)).toBe(true);
  for (const value of ["", publisherKey.slice(1), publisherKey + "0", publisherKey.toUpperCase(),
    publisherKey + "\n", "x".repeat(64), 1, null, undefined, [publisherKey]]) {
    expect(validPublisherKey(value)).toBe(false);
  }
});

it("keeps edition refusals final and commits a key handover only from a new native snapshot", async () => {
  const { port, store, mount } = setup();
  const bound = { ...item, publisherKey, publisherSequence: 1 };
  port.list.mockResolvedValue({ revision: 1, packages: [bound] });
  mount();
  await vi.waitFor(() => expect(store.snapshot()?.packages).toEqual([bound]));
  const next = { ...bound, enabled: false, manifest: { ...item.manifest, version: "2.0.0" },
    digest: "d".repeat(64), publisherKey: "b".repeat(64), publisherSequence: 0xffffffff, previous: preview };
  const update = { action: "update" as const, revision: 1, id: sample.id, text: JSON.stringify(next.manifest),
    current: item.digest, digest: next.digest, proof: { publicKey: publisherKey, text: "signed edition" },
    acceptNextKey: next.publisherKey };
  for (const refusal of ["expired", "sequence"]) {
    port.change.mockRejectedValueOnce(refusal);
    await expect(store.change(update)).rejects.toBe(refusal);
    expect(store.snapshot()?.packages).toEqual([bound]);
    expect(store.saving()).toBe(false);
  }
  port.change.mockResolvedValueOnce({ revision: 2, packages: [next] });
  await store.change(update);
  expect(port.change).toHaveBeenLastCalledWith(update);
  expect(port.change).toHaveBeenCalledTimes(3);
  expect(store.snapshot()?.packages).toEqual([next]);
  expect(packageReference(next)).not.toHaveProperty("publisherSequence");
  expect(port.list).toHaveBeenCalledOnce();
  expect(port.listen).toHaveBeenCalledOnce();
});

it.each([{}, { ...enabled, revision: -1 }, { ...enabled, packages: Array(17).fill(item) },
  { ...enabled, packages: [{ ...item, enabled: "false" }] }, { ...enabled, packages: [item, item] },
  { ...enabled, packages: [{ ...item, source: "remote", publisherKey }] },
  { ...enabled, packages: [{ ...item, publisherKey: null }] },
  { ...enabled, packages: [{ ...item, publisherKey: undefined }] },
  { ...enabled, packages: [{ ...item, publisherKey: publisherKey.toUpperCase() }] },
  { ...enabled, packages: [{ ...item, publisherKey, proof: { publicKey: publisherKey, text: "private" } }] },
  { ...enabled, packages: [{ ...item, publisherSequence: 1 }] },
  { ...enabled, packages: [{ ...item, publisherKey, previous: { ...preview, publisherSequence: 1 } }] },
  ...[undefined, null, 0, -1, 0x100000000, 1.5, "1"].map(publisherSequence =>
    ({ ...enabled, packages: [{ ...item, publisherKey, publisherSequence }] })),
  { ...enabled, packages: [{ ...item, previous: { ...preview, publisherKey } }] },
  { ...enabled, packages: [{ ...item, manifest: { ...sample, contributes: [{}] } }] },
])("deactivates packages on malformed replies", async bad => {
  const { port, store, mount, notify, off } = setup();
  mount();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(enabled));
  port.list.mockResolvedValue(bad as PackageSnapshot);
  await notify();
  expect(store.snapshot()).toBeUndefined();
  expect(off).toHaveBeenCalledOnce();
  expect(store.failed()).toBe(true);
  port.list.mockResolvedValue(empty);
  await store.refresh();
  expect(store.snapshot()).toEqual(empty);
});

it("checks UTF-8 bytes before IPC and preserves duplicate keys for the native parser", async () => {
  const { port, store } = setup();
  await expect(store.preview("Я".repeat(MAX_PACKAGE_BYTES / 2 + 1))).rejects.toBe("limit");
  expect(port.preview).not.toHaveBeenCalled();
  const input = '{"schema":1,"schema":1}';
  port.preview.mockRejectedValue("invalid");
  await expect(store.preview(input)).rejects.toBe("invalid");
  expect(port.preview).toHaveBeenCalledWith(input);
});

it("accepts the inspector example with both grants and rejects mismatched IPC projections", async () => {
  const { port, store } = setup();
  const input = JSON.stringify(inspector);
  const inspected = { ...preview, manifest: inspector as PackageManifest };
  port.preview.mockResolvedValue(inspected);
  const result = await store.preview(input);
  expect(result.manifest.contributes.map(c => c.query)).toEqual(["session.progress/1", "session.subagents/1"]);
  expect(result.manifest.permissions).toEqual(["session.progress.render/1", "session.subagents.render/1"]);
  const wrong = [
    { slot: "session.inspector/2" }, { slot: "sessions.view/1" }, { slot: "overview.metric/1" },
    { query: "sessions.background/1" }, { query: "overview.all/1" }, { query: "session.text/1" },
    { scope: "all" }, { scope: undefined },
  ];
  for (const change of wrong) {
    const contributes = [inspector.contributes[0], { ...inspector.contributes[1], ...change }];
    port.preview.mockResolvedValueOnce({ ...inspected, manifest: { ...inspector, contributes } as PackageManifest });
    await expect(store.preview(input)).rejects.toBe("storage");
  }
  expect(port.change).not.toHaveBeenCalled();
});

it("admits widgets only with a valid local command, selection scope and matching declarations", async () => {
  const { port, store, mount } = setup();
  const inspect = (manifest: unknown) => {
    port.preview.mockResolvedValueOnce({ ...preview, manifest: manifest as PackageManifest });
    return store.preview(JSON.stringify(manifest));
  };
  for (const manifest of [messageMix, outcomes]) {
    await expect(inspect(manifest)).resolves.toStrictEqual({ ...preview, manifest });
  }
  const [part] = messageMix.contributes;
  const { widget, ...missing } = part;
  const mixed = {
    ...messageMix, contributes: [part, ...activity.contributes],
    requires: { extensions: 1, features: [part.slot, activity.contributes[0].slot, part.query, activity.contributes[0].query] },
    permissions: [...messageMix.permissions, ...activity.permissions],
  };
  await expect(inspect(mixed)).resolves.toStrictEqual({ ...preview, manifest: mixed });
  const invalid = { ...messageMix, contributes: [missing] };
  for (const bad of [invalid,
    { ...mixed, permissions: [...mixed.permissions].reverse() },
    { ...mixed, contributes: [part, { ...activity.contributes[0], id: part.id }] },
    ...[{ widget: null }, { widget: { ...widget, title: "" } }, { slot: "session.inspector/1" },
      { query: "activity.groups/1" }, { id: "local.cmd" }, { scope: "other" }, { command: "toggle" },
      { workflow: null }, { engine: null }, { rules: grouped.contributes[0].rules }]
      .map(patch => ({ ...messageMix, contributes: [{ ...part, ...patch }] })),
    { ...activity, contributes: [{ ...activity.contributes[0], widget }] },
    { ...grouped, contributes: [{ ...grouped.contributes[0], widget: null }] },
    { ...messageMix, contributes: [part, { ...part, id: "again" }] },
    { ...messageMix, permissions: grouped.permissions },
    { ...messageMix, permissions: [...messageMix.permissions, ...grouped.permissions] },
    { ...messageMix, requires: activity.requires },
  ]) await expect(inspect(bad)).rejects.toBe("storage");
  const previous = { ...preview, manifest: invalid as PackageManifest };
  port.list.mockResolvedValue({ revision: 1, packages: [{ ...item, manifest: messageMix as PackageManifest, previous }] });
  mount();
  await vi.waitFor(() => expect(store.failed()).toBe(true));
  expect(store.snapshot()).toBeUndefined();
  expect(port.change).not.toHaveBeenCalled();
});

it("admits Activity breakdown only for the selected-session inspector and preserves the native grant decision", async () => {
  const { port, store } = setup();
  const input = JSON.stringify(activity);
  const manifest = activity as PackageManifest;
  port.preview.mockResolvedValue({ ...preview, manifest });
  const reviewed = await store.preview(input);
  expect(reviewed.manifest.contributes).toEqual([
    { id: "breakdown", slot: "session.inspector/1", query: "activity.breakdown/1", scope: "selection" },
  ]);
  expect(reviewed.manifest.permissions).toEqual(["activity.breakdown.render/1"]);
  for (const edit of [{ slot: "sessions.view/1" }, { scope: "history" }, { query: "activity.text/1" }]) {
    const contributes = [{ ...activity.contributes[0], ...edit }];
    port.preview.mockResolvedValueOnce({ ...preview, manifest: { ...activity, contributes } as PackageManifest });
    await expect(store.preview(input)).rejects.toBe("storage");
  }
  const extra = JSON.stringify({ ...activity, permissions: ["activity.breakdown.render/1", "activity.text.read/1"] });
  port.preview.mockRejectedValueOnce("permissions");
  await expect(store.preview(extra)).rejects.toBe("permissions");
  expect(port.preview).toHaveBeenLastCalledWith(extra);
  expect(port.change).not.toHaveBeenCalled();
});

it("drops active grants if the native list contains an invalid inspector scope or permission list", async () => {
  const { port, store, mount, notify } = setup();
  const live = { ...item, manifest: inspector as PackageManifest };
  port.list.mockResolvedValue({ revision: 1, packages: [live] });
  mount();
  await vi.waitFor(() => expect(store.snapshot()?.packages).toEqual([live]));
  const malformed: PackageManifest = {
    ...live.manifest,
    // @ts-expect-error Untrusted IPC can violate the selected-session scope.
    contributes: [{ ...live.manifest.contributes[0], scope: "fleet" }],
  };
  port.list.mockResolvedValue({ revision: 2, packages: [{ ...live, manifest: malformed }] });
  await notify();
  expect(store.snapshot()).toBeUndefined();
  expect(store.failed()).toBe(true);
  port.list.mockResolvedValue({ revision: 3, packages: [{ ...live, manifest: { ...live.manifest, permissions: ["<script>"] } }] });
  await store.refresh();
  expect(store.snapshot()).toBeUndefined();
  expect(store.failed()).toBe(true);
});

it("counts a failed subscription and a late read without keeping state or starting any retries", async () => {
  const { port, store, mount } = setup();
  port.listen.mockRejectedValueOnce(new Error("private path"));
  const leave = mount();
  await vi.waitFor(() => expect(store.failed()).toBe(true));
  expect(store.diagnostics()).toMatchObject({ failures: 1, subscribed: false, reads: 0 });
  let finish!: (value: PackageSnapshot) => void;
  port.list.mockReturnValueOnce(new Promise(r => finish = r));
  const refresh = store.refresh();
  await vi.waitFor(() => expect(store.diagnostics().pending).toBe(1));
  leave();
  finish(enabled);
  await refresh;
  expect(store.snapshot()).toBeUndefined();
  expect(store.diagnostics()).toEqual({ viewers: 0, subscribed: false, pending: 0, reads: 1, failures: 1,
    lastMs: expect.any(Number) });
  expect(port.list).toHaveBeenCalledOnce();
  expect(port.listen).toHaveBeenCalledTimes(2);
});

it("checks bounded disjoint Activity rules before rendering a preview or a saved version", async () => {
  const { port, store, mount } = setup();
  const input = JSON.stringify(grouped);
  const manifest = grouped as PackageManifest;
  const contribution = grouped.contributes[0];
  const { rules } = contribution;
  const group = rules.groups[0];
  const reviewed = { ...preview, manifest };
  port.preview.mockResolvedValue(reviewed);
  expect(await store.preview(input)).toEqual(reviewed);
  const inspect = (rules: unknown, base = grouped, overrides = {}) => {
    const contributes = [{ ...base.contributes[0], rules }];
    port.preview.mockResolvedValueOnce({ ...preview, manifest: { ...base, contributes, ...overrides } as PackageManifest });
    return store.preview(input);
  };
  const max = { display: "counts", groups: [
    { id: "x", kinds: activityKinds.slice(0, 8) }, { id: "y", kinds: activityKinds.slice(8) },
  ] };
  await expect(inspect(max)).resolves.toBeDefined();
  const ok = { id: "done", kinds: ["PostToolUse"] };
  const error = { id: "failed", kinds: ["PostToolUseFailure"] };
  const display = "percentage";
  await expect(inspect({ display, groups: [error, ok] })).resolves.toBeDefined();
  for (const groups of [[ok], [error], [ok, error, group],
    [ok, { ...error, kinds: ["StopFailure"] }],
    [ok, { ...error, kinds: ["PostToolUseFailure", "StopFailure"] }],
    [{ ...ok, kinds: ["PostToolUse", "PostToolUseFailure"] }],
  ]) await expect(inspect({ display, groups })).rejects.toBe("storage");
  for (const invalid of [null, undefined, {}, { ...rules, display: "code" }, { ...rules, fallback: true },
    ...[[], [null], [{ ...group, id: "x".repeat(41) }], [{ ...group, id: "bad id" }],
      [{ ...group, where: "text" }], [{ ...group, kinds: [] }], [{ ...group, kinds: ["detail"] }],
      [{ ...group, kinds: activityKinds.slice(0, 9) }], [{ ...group, kinds: ["Stop", "Stop"] }],
      [group, { ...group, id: "y" }], [group, { ...group, kinds: ["Stop"] }],
      activityKinds.slice(0, 5).map((kind, i) => ({ id: "g" + i, kinds: [kind] })),
    ].map(groups => ({ ...rules, groups })),
  ]) await expect(inspect(invalid)).rejects.toBe("storage");
  await expect(inspect(rules, grouped, { permissions: ["activity.breakdown.render/1"] })).rejects.toBe("storage");
  await expect(inspect(rules, grouped, { requires: activity.requires })).rejects.toBe("storage");
  await expect(inspect(rules, grouped, { contributes: [{ ...activity.contributes[0], rules }] })).rejects.toBe("storage");
  const invalid = { ...manifest, contributes: [{ ...contribution, rules: null }] } as unknown as PackageManifest;
  port.list.mockResolvedValue({ revision: 1, packages: [
    { ...item, manifest, previous: { ...reviewed, manifest: invalid } },
  ] });
  mount();
  await vi.waitFor(() => expect(store.failed()).toBe(true));
  expect(store.snapshot()).toBeUndefined();
});

it("does not retry or reload after the repository refused the reviewed file", async () => {
  const { port, store, mount } = setup();
  port.list.mockResolvedValueOnce(empty);
  port.change.mockRejectedValueOnce("repository");
  mount();
  await vi.waitFor(() => expect(store.snapshot()).toEqual(empty));
  const proof: CatalogProof = { publicKey: publisherKey, text: "signed edition",
    repository: true, repositorySource: "a".repeat(64), repositorySaved: false };
  const install = { action: "install" as const, id: sample.id, text: JSON.stringify(sample),
    revision: empty.revision, digest: preview.digest, proof };
  await expect(store.change(install)).rejects.toBe("repository");
  expect(port.change).toHaveBeenCalledExactlyOnceWith(install);
  expect(port.list).toHaveBeenCalledOnce();
  expect(store.snapshot()).toEqual(empty);
  expect(store.saving()).toBe(false);
});
