import { expect, it, vi } from "vitest";
import { loader } from "./data";
import { report } from "./api";

vi.mock("./api", () => ({ remoteLanes: 4, report: vi.fn() }));
vi.mock("../../store/machines", () => ({ machineCards: {} }));
vi.mock("../../store/catalog", () => ({ catalog: {} }));
vi.mock("../../store/organization", () => ({}));
vi.mock("../../store/accounts", () => ({}));
vi.mock("../../store/accountMarks", () => ({}));
vi.mock("../../store/settings", () => ({}));
vi.mock("../../bridge", () => ({}));
vi.mock("./usage.worker?worker", () => ({
  default: class {
    onmessage!: (event: { data: unknown }) => void;
    postMessage({ page }: { page?: string }) {
      const data = page ? { meta: JSON.parse(page), remaining: 0 } : { remaining: 0 };
      queueMicrotask(() => this.onmessage({ data }));
    }
    terminate() {}
  },
}));

it("bounds simultaneous reads, keeps the local lane and discards a failed peer's prefix", async () => {
  const hosts = ["", ...Array.from({ length: 255 }, (_, i) => "peer-" + i)];
  const active = new Set<number>();
  let peak = 0;
  let collision = false;
  const call = vi.mocked(report).mockImplementation(async (host, req, _cancelled, lane) => {
    if (active.has(lane) || Boolean(host) !== Boolean(lane)) collision = true;
    active.add(lane);
    peak = Math.max(peak, active.size);
    await Promise.resolve();
    active.delete(lane);
    if ((req as { cursor?: number }).cursor && host === "peer-2") throw Error();
    return JSON.stringify({
      entries: 3, days: 14, enabled: true, next: (req as { cursor?: number }).cursor ? undefined : 1,
    });
  });
  const reader = loader(vi.fn(), vi.fn());
  try {
    const meta = await reader.load([1, 2], "local", hosts);
    expect(peak).toBe(5);
    expect(collision).toBe(false);
    expect(call).toHaveBeenCalledTimes(512);
    expect(meta.entries).toBe(255 * 3);
    expect(meta.sources?.filter((s) => s.state !== "ok")).toEqual([{ host: "peer-2", state: "unavailable" }]);
  } finally {
    reader.stop();
  }
});
