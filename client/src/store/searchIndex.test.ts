import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { historyCounts, indexFailure, localHistoryChanged, monitorIndex, searchMachines, setIndexOpen, updateJob,
  visibleJobs, working, type IndexStatus } from "./searchIndex";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const host = { computer: "", machine: "here", online: true };
const status = (elapsed: number, bytes: number | null, started = 10) => ({
  progress: { state: "running", started, elapsed_seconds: elapsed, remaining_bytes: bytes },
  coverage: { messages: 3 },
  catalog: { discovery: "complete", queued_paths: 20, pending_paths: 4 },
}) as IndexStatus;

it("warms a newly queried peer once even if unrelated writes keep the catalog stale", async () => {
  vi.useFakeTimers();
  const command = vi.mocked(invoke);
  const peer = { ...host, computer: "studio" };
  const cold = status(0, null), running = status(0, null), busy = status(8, null);
  cold.progress.state = busy.progress.state = "complete";
  cold.catalog.discovery = "incomplete";
  busy.catalog.discovery = "stale";
  command.mockResolvedValueOnce(cold).mockResolvedValueOnce(running).mockResolvedValueOnce(busy);
  try {
    searchMachines([peer]);
    monitorIndex(peer.computer, peer.machine);
    await vi.advanceTimersByTimeAsync(180_000);
    expect(command.mock.calls.map(([, args]) => args)).toEqual([false, true, false]
      .map((resume) => ({ computer: peer.computer, resume })));
    expect(visibleJobs()).toEqual([]);
  } finally {
    searchMachines([]);
    command.mockReset();
    vi.useRealTimers();
  }
});

it("coalesces incoming history and silently continues a progressing pass without another query", async () => {
  vi.useFakeTimers();
  const command = vi.mocked(invoke);
  const next = (state: IndexStatus["progress"]["state"], remaining: number) => {
    const s = status(120, remaining);
    s.progress.state = state;
    command.mockResolvedValueOnce(s);
  };
  try {
    searchMachines([host]);
    next("starting", 200);
    next("paused", 100);
    next("starting", 100);
    next("paused", 100);
    for (let i = 0; i < 100; ++i) localHistoryChanged();
    expect(command).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(command).toHaveBeenCalledExactlyOnceWith("content_search_index", { computer: "", resume: true });
    expect(visibleJobs()).toEqual([]);
    setIndexOpen(true);
    expect(visibleJobs()).toHaveLength(1);
    setIndexOpen(false);
    monitorIndex("", "here");
    await vi.advanceTimersByTimeAsync(15_000);
    expect(visibleJobs()).toEqual([]);
    await vi.advanceTimersByTimeAsync(200_000);
    expect(command.mock.calls.map(([, args]) => args)).toEqual([true, false, true, false]
      .map((resume) => ({ computer: "", resume })));
    expect(visibleJobs()).toEqual([]);
  } finally {
    setIndexOpen(false);
    searchMachines([]);
    vi.useRealTimers();
  }
});

it("measures a stable pass and drops stale estimates on growth, pause or a new pass", () => {
  const first = updateJob(host, status(1, 200));
  expect(first.estimate).toBeUndefined();
  const next = updateJob(first, status(6, 150));
  expect(next.estimate).toBe(15);
  for (const sample of [status(10, null), status(11, 150), status(10, 160), status(10, 110, 20)])
    expect(updateJob(next, sample).estimate).toBeUndefined();
  const paused = status(120, 110);
  paused.progress.state = "paused";
  const stopped = updateJob(next, paused);
  expect(stopped.estimate).toBeUndefined();
  expect(working(stopped)).toBe(false);
  expect(working({ ...next, online: false })).toBe(false);
  const complete = status(9, null);
  complete.progress.state = "complete";
  expect(updateJob(next, complete).finished).toBe(true);
  expect(updateJob(host, complete).finished).toBeFalsy();
});

it("keeps skipped records separate from missing files and accepts old peers", () => {
  const c = { ...status(1, null).coverage, unavailable_sources: 8 };
  expect(historyCounts(c)).toEqual({ partial: 0, missing: 0, other: 8 });
  expect(historyCounts({ ...c, partial_sources: 4, missing_sources: 3 }))
    .toEqual({ partial: 4, missing: 3, other: 1 });
  expect(historyCounts({ ...c, partial_sources: 8, missing_sources: 1 }).other).toBe(0);
});

it("distinguishes index privacy errors from connection failures without exposing stderr", () => {
  expect(indexFailure("hgs: Search index directory must be private and owned by this user")).toBe("owner");
  expect(indexFailure("hgs: Search index file is not private")).toBe("permissions");
  expect(indexFailure("hgs did not answer in time")).toBe("timeout");
  expect(indexFailure("unexpected /private/path")).toBe("unknown");
});
