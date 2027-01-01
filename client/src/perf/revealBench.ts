import { projectListFixture } from "../store/projectListFixture";
import { revealRow, selectedKey, setSelectedKey, setStateFilter } from "../store/ui";
import type { Batch } from "../types";
import { heldNeighbours, listRows } from "../ui/sessions/model";

const frame = () => new Promise(resolve => requestAnimationFrame(resolve));

// The same pages above the same project boundary in both clients. Choose
// the launch point explicitly so adaptive delivery cannot change the work.
export async function revealBench(apply: (part: Partial<Batch>) => void) {
  const mode = new URL(location.href).searchParams.get("label");
  if (mode !== "early" && mode !== "late") throw new Error("Use --label early or --label late");
  const size = 50_000, step = 256, after = 41 * step;
  const delayed = import.meta.env.VITE_BENCH_DELAY_PLACEMENT === "1";
  const sync = import.meta.env.VITE_BENCH_SYNC_NOTICE === "1";
  const { initial, rows } = projectListFixture(size + 1, 2);
  // Only the launch is in the second project.
  for (let i = 2; i <= size; i++) {
    initial.groups[i].group = "p0";
    initial.groups[i].rank = i * 1024;
    rows[i].row.project = "p0";
  }
  const page = (start: number, end: number) => ({
    upserts: rows.slice(start, end), groups: initial.groups.slice(start, end),
  });
  setStateFilter("all");
  const first = page(2, step + 1);
  // Keep one session waiting for its rank outside the reveal neighbours.
  if (delayed) {
    const { headers, default_project } = initial.grouping;
    headers.unshift(headers.pop()!);
    initial.groups[0].group = rows[0].row.project = default_project;
  }
  apply({ ...initial, replaces: [{ computer: "", rows: [rows[0], ...first.upserts] }],
    groups: delayed ? first.groups : [initial.groups[0], ...first.groups],
    computers: [{ ...initial.computers[0], catalog_pending: true }] });
  await frame();
  await frame();
  const panel = document.querySelector<HTMLElement>(".sp-scroll")!;
  const target = "\nrun:1", selector = `.vrow[data-key="${CSS.escape(target)}"] .sbadge`;
  const reveal = async () => {
    apply(page(1, 2));
    setSelectedKey(target);
    revealRow(target);
    await frame();
    await frame();
  };
  let top: number | undefined, held = 0, hits = 0;
  function verify() {
    const badge = panel.querySelector<HTMLElement>(selector);
    const box = badge?.getBoundingClientRect();
    if (!badge || !box || selectedKey() !== target || (top !== undefined && top !== box.top)
      || !badge.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2))) {
      throw new Error(`Selection lost or moved after ${hits} successful checks`);
    }
    top = box.top;
    if (heldNeighbours()?.length) held++;
    hits++;
  }
  const samples: number[] = [];
  const started = performance.now();
  for (let start = step + 1; start <= size; start += step) {
    if (mode === "early" && start === after + 1) await reveal();
    const update: Partial<Batch> = page(start, start + step);
    // Busy and ready can arrive on consecutive pulls with newly decoded
    // but identical headers. Prepare them outside the application timer.
    if (sync && (samples.length === 181 || samples.length === 182)) {
      update.grouping = { ...initial.grouping, busy: samples.length === 181,
        headers: initial.grouping.headers.map(h => ({ ...h })) };
    }
    const before = performance.now();
    apply(update);
    samples.push(performance.now() - before);
    await frame();
    if (mode === "early" && start > after) verify();
  }
  if (mode === "late") await reveal();
  apply({ computers: initial.computers, groups: delayed ? [initial.groups[0]] : [] });
  await frame();
  await frame();
  verify();
  const elapsed = performance.now() - started;
  const cards = listRows().filter(row => row.type === "card");
  if (cards.length !== size + 1 || cards.at(-1)?.id !== target ||
      cards.slice(0, size).some((card, i) => card.id !== (i ? "\nrun:" + (i + 1) : "\nrun:0")) ||
      heldNeighbours() || (mode === "early" && held !== hits - 1)) throw new Error("Unexpected final order or temporary neighbours");
  return { harness: "Session launch during catalog loading", platform: {},
    samples: { append: samples, ...(sync && { sync: samples.slice(181, 183) }) },
    result: { mode, delayed, hits, held, elapsed, apply: samples.reduce((a, b) => a + b, 0), max: Math.max(...samples) } };
}
