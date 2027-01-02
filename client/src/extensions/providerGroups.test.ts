// @vitest-environment happy-dom
import { createEffect, createMemo, createRoot, createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import * as visibility from "../store/visibility";
import type { Session } from "../ui/sessions/types";
import { parseProviderGroups, trackProviderGroups } from "./providerGroups";
import { addProviderGroups, mountProviderGroups, providerNotices } from "./providerSessionGroups";

const uuid = (n: number) => "abcdef00-0000-0000-0000-" + n.toString(16).padStart(12, "0");
const member = { machine: uuid(1), launch: uuid(2), run: uuid(3), conversation: uuid(4), label: "Scout", primary: true };
const group = { id: "survey-1.data", label: "Survey", members: [member] };
const snapshot = { generation: uuid(5), groups: [group] };
const withGroups = (...groups: unknown[]) => ({ ...snapshot, groups });
const withMembers = (...members: unknown[]) => withGroups({ ...group, members });

it("preserves optional notices in wire order, including empty and memberless projections", () => {
  const notices = ["🌟".repeat(96), "Zulu", "Alpha", "7", "6", "5", "4", "3"];
  expect(parseProviderGroups(snapshot)).toStrictEqual(snapshot);
  expect(parseProviderGroups({ ...snapshot, notices: [] })).toStrictEqual({ ...snapshot, notices: [] });
  const wire = { ...withGroups(), notices };
  const parsed = parseProviderGroups(wire);
  expect(parsed).toStrictEqual(wire);
  expect(parsed?.notices).not.toBe(notices);
});

it("rejects the entire projection for malformed, ambiguous or excessive notices", () => {
  for (const notices of [null, undefined, "one", {}, new Array(1), ["one", "two", "one"],
    Array.from({ length: 9 }, (_, i) => String(i))])
    expect(parseProviderGroups({ ...snapshot, notices })).toBeUndefined();
  for (const bad of [false, null, 1, [], {}, "", " leading", "trailing\u3000", "a\nb", "a\u200b",
    "\u202e", "\ud800", "🌟".repeat(97)])
    expect(parseProviderGroups({ ...snapshot, notices: ["valid", bad] })).toBeUndefined();
  expect(parseProviderGroups({ ...snapshot, notices: [], extra: true })).toBeUndefined();
  expect(parseProviderGroups({ ...withMembers(), notices: ["valid"] })).toBeUndefined();
});

it("accepts only distinct, explicitly typed member selections within a provider", () => {
  const selection = "member." + "a".repeat(32);
  const chosen = { ...member, selection };
  const other = { ...member, machine: uuid(6), primary: false };
  const mixed = withMembers(chosen, other);
  expect(parseProviderGroups(mixed)).toEqual(mixed);
  for (const bad of [null, undefined, "", 42, "a".repeat(32), selection.slice(1), selection + "0", selection + "\n",
    selection.replace(".", "/"), selection.toUpperCase(), "member." + "A".repeat(32)])
    expect(parseProviderGroups(withMembers({ ...member, selection: bad }))).toBeUndefined();
  expect(parseProviderGroups(withGroups({ ...group, members: [chosen] },
    { ...group, id: "another", members: [{ ...other, selection }] }))).toBeUndefined();
});

it("joins a mixed group only on the complete native conversation ID", () => {
  const kimi = { ...member, launch: uuid(6), run: uuid(7), conversation: "session_" + uuid(8),
    primary: false, selection: "member." + "a".repeat(32) };
  const wire = { ...withMembers(member, kimi), notices: ["Ready"] };
  const parsed = parseProviderGroups(wire);
  expect(parsed).toStrictEqual(wire);
  const sources = new Map([["fixture.panels", parsed!]]);
  const join = (conversationId: string) => addProviderGroups(new Map(), () => [
    { key: "chosen", launchId: kimi.launch, runId: kimi.run, conversationId } as Session,
  ], () => kimi.machine, sources);
  expect(join(kimi.conversation).has("chosen")).toBe(true);
  expect(join(uuid(8)).size).toBe(0);
  expect(join("session_" + uuid(9)).size).toBe(0);
  for (const bad of ["session_", "session_" + kimi.conversation, kimi.conversation.toUpperCase(),
    "session_00000000-0000-0000-0000-000000000000", "session_" + uuid(8).replaceAll("-", "")])
    expect(parseProviderGroups(withMembers(member, { ...kimi, conversation: bad }))).toBeUndefined();
  for (const field of ["machine", "launch", "run"])
    expect(parseProviderGroups(withMembers({ ...member, [field]: kimi.conversation }))).toBeUndefined();
});

it("preserves guest order, permits no primary and bounds the complete projection", () => {
  const label = "🌟".repeat(64);
  const groups = Array.from({ length: 16 }, (_, i) => ({
    id: String(16 - i).padStart(64, "0"), label,
    members: Array.from({ length: 4 }, (_, j) => ({
      ...member, launch: uuid(i * 4 + j), label, primary: i > 0 && j === 2,
    })),
  }));
  expect(parseProviderGroups(withGroups())).toEqual(withGroups());
  expect(parseProviderGroups(withGroups(...groups))).toEqual(withGroups(...groups));
  const many = Array.from({ length: 17 }, (_, i) => ({
    ...group, id: String(i), members: [{ ...member, launch: uuid(i) }],
  }));
  expect(parseProviderGroups(withGroups(...many))).toBeUndefined();
  groups[15].members.push({ ...member, launch: uuid(100), primary: false });
  expect(parseProviderGroups(withGroups(...groups))).toBeUndefined();
});

it("refuses extra fields, missing members, ambiguous groups and duplicate launch bindings", () => {
  const other = { ...member, machine: uuid(6), primary: false };
  expect(parseProviderGroups(withMembers(other, member))).toEqual(withMembers(other, member));
  for (const value of [
    null, {}, [snapshot], { ...snapshot, handle: "leak" }, { ...snapshot, groups: null },
    withGroups({ ...group, command: "start" }), withMembers({ ...member, handle: "leak" }),
    withMembers(), withMembers(null), withGroups({ ...group, members: "all" }),
    withGroups(group, { ...group, members: [other] }),
    withMembers(member, { ...other, primary: true }),
    withGroups(group, { ...group, id: "other", members: [{ ...member, run: uuid(6), conversation: uuid(7) }] }),
    withMembers(member, { ...member, primary: false }),
  ]) expect(parseProviderGroups(value)).toBeUndefined();
  for (const primary of [null, 1, "true", undefined])
    expect(parseProviderGroups(withMembers({ ...member, primary }))).toBeUndefined();
});

it("admits only canonical nonzero identities, safe labels and bounded group IDs", () => {
  for (const value of [null, "", 3, "00000000-0000-0000-0000-000000000000", uuid(1).toUpperCase(),
    uuid(1).replaceAll("-", ""), uuid(1) + "\n", "alias"]) {
    expect(parseProviderGroups({ ...snapshot, generation: value })).toBeUndefined();
    for (const field of ["machine", "launch", "run", "conversation"])
      expect(parseProviderGroups(withMembers({ ...member, [field]: value }))).toBeUndefined();
  }
  for (const label of ["", " a", "a\u3000", "🌟".repeat(65), "\n", "\u009f", "a\u200b", "a\u202e", "\u2066", "\ud800", 0]) {
    expect(parseProviderGroups(withGroups({ ...group, label }))).toBeUndefined();
    expect(parseProviderGroups(withMembers({ ...member, label }))).toBeUndefined();
  }
  for (const id of ["", "A", "a_b", "a/b", "a".repeat(65), 1])
    expect(parseProviderGroups(withGroups({ ...group, id }))).toBeUndefined();
});

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke }));
const first = "maple.forecast", second = "cedar.notes";
const request = (provider: string) => ["provider_views", { request: { op: "groups", provider } }];
const settle = () => vi.advanceTimersByTimeAsync(0);
let stop: (() => void) | undefined;

function controls() {
  vi.useFakeTimers();
  const [ids, setIds] = createSignal<string[]>([]);
  const [hidden, setHidden] = createSignal(false);
  vi.spyOn(visibility, "pageHidden").mockImplementation(hidden);
  return { ids, setIds, setHidden };
}

function track(installation?: (id: string) => string | undefined) {
  const { ids, setIds, setHidden } = controls();
  const groups = createRoot(dispose => {
    stop = dispose;
    return trackProviderGroups(ids, installation);
  });
  return { groups, setIds, setHidden };
}

function mount(installation?: (id: string) => string | undefined) {
  const { ids, setIds, setHidden } = controls();
  const rows = vi.fn(() => []);
  const notices = createRoot(dispose => {
    stop = dispose;
    mountProviderGroups(ids, installation);
    createEffect(() => { addProviderGroups(new Map(), rows, () => undefined); });
    return createMemo(() => providerNotices(first));
  });
  return { notices, rows, setIds, setHidden };
}

afterEach(() => {
  stop?.();
  stop = undefined;
  invoke.mockReset();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("drops a prior installation's groups and its outstanding read when only the UI generation changes", async () => {
  const [generation, replace] = createSignal("1".repeat(32));
  const { groups, setIds } = track(generation);
  let release!: () => void;
  const replacement = { ...snapshot, generation: uuid(7) };
  invoke.mockResolvedValueOnce(snapshot)
    .mockReturnValueOnce(new Promise(resolve => { release = () => resolve(snapshot); }))
    .mockResolvedValueOnce(replacement);
  setIds([first]);
  await settle();
  expect(groups().get(first)).toEqual(snapshot);
  await vi.advanceTimersByTimeAsync(10_000);
  replace("2".repeat(32));
  expect(groups().size).toBe(0);
  expect(invoke).toHaveBeenCalledTimes(2);
  release();
  await settle();
  expect(invoke.mock.calls).toEqual([request(first), request(first), request(first)]);
  expect(groups().get(first)).toEqual(replacement);
});

it("polls only visible active providers, skips unchanged results and removes failures", async () => {
  const { groups, setIds, setHidden } = track();
  await vi.advanceTimersByTimeAsync(30_000);
  setHidden(true);
  setIds([first]);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ groups: snapshot.groups, generation: snapshot.generation })
    .mockResolvedValueOnce({ ...snapshot, generation: uuid(9) })
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce(withMembers());
  setHidden(false);
  await settle();
  const original = groups();
  expect(original.get(first)).toEqual(snapshot);
  setIds([first]);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(invoke.mock.calls).toEqual([request(first), request(first)]);
  expect(groups()).toBe(original);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(groups().get(first)?.generation).toBe(uuid(9));
  await vi.advanceTimersByTimeAsync(10_000);
  expect(groups().size).toBe(0);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(groups().get(first)).toEqual(snapshot);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(groups().size).toBe(0);
  setHidden(true);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(invoke).toHaveBeenCalledTimes(6);
});

it("serializes reads across list changes and ignores late replies after pause or disposal", async () => {
  const { groups, setIds } = track();
  let release!: (value: unknown) => void;
  const held = () => new Promise(resolve => { release = resolve; });
  invoke.mockImplementationOnce(held).mockResolvedValueOnce(snapshot).mockImplementationOnce(held)
    .mockImplementationOnce(held).mockImplementationOnce(held);
  setIds([first]);
  setIds([first, second]);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(invoke.mock.calls).toEqual([request(first)]);
  release(snapshot);
  await settle();
  expect([...groups().keys()]).toEqual([first, second]);
  setIds([second]);
  expect([...groups().keys()]).toEqual([second]);
  await vi.advanceTimersByTimeAsync(10_000);
  setIds([]);
  expect(groups().size).toBe(0);
  setIds([second]);
  expect(invoke.mock.calls).toEqual([request(first), request(second), request(second)]);
  release(snapshot);
  await settle();
  expect(groups().size).toBe(0);
  release(withGroups());
  await settle();
  expect(groups().get(second)).toEqual(withGroups());
  await vi.advanceTimersByTimeAsync(10_000);
  stop?.();
  release(snapshot);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(groups().get(second)).toEqual(withGroups());
  expect(invoke).toHaveBeenCalledTimes(5);
  expect(vi.getTimerCount()).toBe(0);
});

it("stops a pass on hide and starts a fresh one only for providers still enabled", async () => {
  const { groups, setIds, setHidden } = track();
  let release!: (value: unknown) => void;
  invoke.mockReturnValueOnce(new Promise(resolve => { release = resolve; })).mockResolvedValue(snapshot);
  setIds([first, second]);
  setHidden(true);
  release(snapshot);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(groups().size).toBe(0);
  expect(invoke.mock.calls).toEqual([request(first)]);
  setIds([second]);
  setHidden(false);
  await settle();
  expect(invoke.mock.calls).toEqual([request(first), request(second)]);
  expect(groups().get(second)).toEqual(snapshot);
  setIds([]);
  await vi.advanceTimersByTimeAsync(30_000);
  expect(groups().size).toBe(0);
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(vi.getTimerCount()).toBe(0);
});

it("keeps a busy binding for at most one poll and only for a reverified generation", async () => {
  const { groups, setIds } = track();
  const busy = { status: "busy", generation: snapshot.generation };
  invoke.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(busy).mockResolvedValueOnce(busy)
    .mockResolvedValueOnce(snapshot).mockResolvedValueOnce({ ...busy, generation: uuid(8) })
    .mockResolvedValueOnce(snapshot).mockResolvedValueOnce({ ...busy, extra: true });
  setIds([first]);
  await settle();
  for (const shown of [true, false, true, false, true, false]) {
    await vi.advanceTimersByTimeAsync(10_000);
    expect(groups().has(first)).toBe(shown);
  }
});

it("cannot renew a busy projection indefinitely across hide and show", async () => {
  const { groups, setIds, setHidden } = track();
  invoke.mockResolvedValueOnce(snapshot).mockResolvedValue({ status: "busy", generation: snapshot.generation });
  setIds([first]);
  await settle();
  await vi.advanceTimersByTimeAsync(10_000);
  expect(groups().has(first)).toBe(true);
  setHidden(true);
  expect(groups().size).toBe(0);
  setHidden(false);
  await settle();
  expect(groups().size).toBe(0);
});

it("clears notices on the first busy reply without rebuilding session membership", async () => {
  const { notices, rows, setIds } = mount();
  const busy = { status: "busy", generation: snapshot.generation };
  invoke.mockResolvedValueOnce({ ...snapshot, notices: ["Checking"] })
    .mockResolvedValueOnce({ ...snapshot, notices: ["Ready"] })
    .mockResolvedValueOnce(busy)
    .mockResolvedValueOnce({ ...snapshot, notices: [] })
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ ...snapshot, generation: uuid(8), notices: ["Replacement"] })
    .mockResolvedValueOnce({ ...snapshot, notices: ["", "invalid"] });
  setIds([first]);
  await settle();
  expect(notices()).toEqual(["Checking"]);
  for (const expected of [["Ready"], undefined, [], undefined]) {
    await vi.advanceTimersByTimeAsync(10_000);
    expect(notices()).toEqual(expected);
    expect(rows).toHaveBeenCalledOnce();
  }
  await vi.advanceTimersByTimeAsync(10_000);
  expect(notices()).toEqual(["Replacement"]);
  expect(rows).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(notices()).toBeUndefined();
  expect(invoke.mock.calls).toEqual(Array.from({ length: 7 }, () => request(first)));
});

it("publishes notices per visible provider even without groups and retires them on removal or failure", async () => {
  const { notices, rows, setIds, setHidden } = mount();
  const report = { ...withGroups(), notices: ["Fresh"] };
  invoke.mockResolvedValueOnce(report)
    .mockResolvedValueOnce({ ...withGroups(), notices: ["Other"] })
    .mockResolvedValueOnce(report).mockRejectedValueOnce(new Error("offline"));
  setIds([first, second]);
  await settle();
  expect(notices()).toEqual(["Fresh"]);
  expect(providerNotices(second)).toEqual(["Other"]);
  setIds([first]);
  expect(providerNotices(second)).toBeUndefined();
  setHidden(true);
  expect(notices()).toBeUndefined();
  setHidden(false);
  await settle();
  expect(notices()).toEqual(["Fresh"]);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(notices()).toBeUndefined();
  expect(rows).not.toHaveBeenCalled();
});

it("ignores late notices across same-ID reactivation and disposal", async () => {
  const [generation, replace] = createSignal("1".repeat(32));
  const { notices, setIds } = mount(generation);
  const report = { ...snapshot, notices: ["Old"] };
  let release!: (value: unknown) => void;
  invoke.mockResolvedValueOnce(report).mockImplementation(() => new Promise(resolve => { release = resolve; }));
  setIds([first]);
  await settle();
  expect(notices()).toEqual(["Old"]);
  await vi.advanceTimersByTimeAsync(10_000);
  replace("2".repeat(32));
  expect(notices()).toBeUndefined();
  release(report);
  await settle();
  expect(notices()).toBeUndefined();
  release({ ...snapshot, notices: ["New"] });
  await settle();
  expect(notices()).toEqual(["New"]);
  await vi.advanceTimersByTimeAsync(10_000);
  stop?.();
  expect(providerNotices(first)).toBeUndefined();
  release(report);
  await settle();
  expect(providerNotices(first)).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
});
