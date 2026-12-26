// Only loaded by the explicitly requested SSH comparison.
import { render } from "solid-js/web";
import { afterNextPaint, summarize } from "../../src/perf/scenarios";
import { catalog, rowId } from "../../src/store/catalog";
import { composer } from "../../src/store/composer";
import { selectedKey } from "../../src/store/ui";
import type { Batch } from "../../src/types";
import { Composer } from "../../src/ui/sessions/Composer";
import { filterCounts } from "../../src/ui/sessions/model";
import { balancedSchedule, overlaps, type BatchStamp, type InputStamp } from "./schedule";
import "../../src/ui/styles/detail.css";

export type Link = { key: string; seconds: 4 | 20; balanced: boolean };
type Phase = "live" | "reconnecting" | "restored";
type Frame = Pick<Batch, "upserts" | "computers"> & {
  seq: number; phase: Phase | "seed"; background: number; elapsedMs: number;
};
type Packet = { frame: Frame; bytes: number; relayMs: number };
type Mode = "navigation" | "typing";
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, Math.max(0, ms)));
function check(ok: unknown, detail: string): asserts ok {
  if (!ok) throw new Error(detail);
}

async function request(link: Link, phase: string) {
  const response = await fetch("/fleet", {
    method: "POST", headers: { "X-Fleet": link.key, "X-Phase": phase }, cache: "no-store",
  });
  check(response.ok && response.body, "SSH relay unavailable");
  return response;
}

async function* receive(link: Link, phase: Phase | "seed"): AsyncGenerator<Packet> {
  const reader = (await request(link, phase)).body!.getReader();
  const decoder = new TextDecoder();
  let pending = "", count = 0, ended = false;
  const expected = phase === "seed" ? 100 : 5 * link.seconds;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    pending += decoder.decode(value, { stream: true });
    for (let end; (end = pending.indexOf("\n")) >= 0;) {
      check(!ended && end <= 262400, "Invalid SSH frame");
      const item = JSON.parse(pending.slice(0, end));
      pending = pending.slice(end + 1);
      if (item.end) { ended = true; continue; }
      check(count < expected && item.frame.seq === count++ && item.frame.phase === phase, "SSH sequence gap");
      yield item;
    }
    check(pending.length <= 262400, "Oversized SSH frame");
  }
  check(!pending && ended && count === expected, "Incomplete SSH stream in " + phase);
}

const timings = () => ({ dispatchDelay: [] as number[], synchronous: [] as number[],
  nextFrame: [] as number[], nextTask: [] as number[] });
type Timings = ReturnType<typeof timings>;
const describe = (samples: Timings) => Object.fromEntries(
  Object.entries(samples).map(([name, values]) => [name, summarize(values)]),
);

async function inputs(mode: Mode, tree: HTMLElement, first: number, link: Link, tick: () => number,
  pair: number, trace: InputStamp[]) {
  const typing = mode === "typing", samples = timings();
  const start = first + (typing ? link.seconds * 500 : 0);
  const schedule = link.balanced ? balancedSchedule(link.seconds, pair, typing) : undefined;
  const count = link.seconds === 20 ? 72 : 12;
  let host: HTMLElement | undefined, dispose: (() => void) | undefined, field: HTMLTextAreaElement | undefined;
  let draft = "", firstTick = -1;
  try {
    if (typing) {
      const key = selectedKey();
      check(key && catalog.rows[key], "No composer selection");
      check(composer.view() && !composer.text(), "Wrong composer binding");
      host = document.createElement("section");
      host.setAttribute("style", "position:fixed;left:402px;top:200px;width:810px");
      document.body.append(host);
      dispose = render(() => <Composer />, host);
      field = host.querySelector<HTMLTextAreaElement>(".cmp-editor")!;
      check(field && !field.disabled && !field.readOnly && field.clientHeight, "Inactive composer");
      field.focus();
    } else tree.focus();
    for (let i = 0; i < count; i++) {
      // Keep input delivery independent of the peer clock and frame callbacks.
      const due = start + (schedule?.[i] ?? 140 + i * (link.seconds * 500 - 450) / count);
      await wait(due - performance.now());
      const old = selectedKey();
      const key = typing ? "steady fleet "[i % 13] : i % 12 < 6 ? "ArrowDown" : "ArrowUp";
      const target = field ?? tree;
      check(document.activeElement === target, "Lost input focus");
      if (!i) firstTick = tick();
      const sent = performance.now();
      target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
      if (typing) {
        check(document.execCommand("insertText", false, key), "WebKit refused text insertion");
        draft += key;
      }
      target.dispatchEvent(new KeyboardEvent("keyup", { key, bubbles: true }));
      samples.synchronous.push(performance.now() - sent);
      samples.dispatchDelay.push(sent - due);
      requestAnimationFrame(() => samples.nextFrame.push(performance.now() - sent));
      samples.nextTask.push(await afterNextPaint() - sent);
      if (schedule) trace.push([due - first, sent - first, sent - first + samples.nextFrame[i],
        sent - first + samples.nextTask[i]]);
      if (field) {
        check(field.value === draft && composer.text() === draft, "Dropped composer input");
      } else {
        const picked = tree.querySelector<HTMLElement>('.vrow[aria-selected="true"]');
        check(picked && picked.dataset.key === selectedKey() && old !== selectedKey(), "Dropped navigation");
        const box = picked.getBoundingClientRect(), panel = tree.getBoundingClientRect();
        check(box.height && box.bottom > panel.top && box.top < panel.bottom, "Selection outside viewport");
      }
    }
    check(samples.nextFrame.length === count && tick() - firstTick >= link.seconds * 1.5,
      "Insufficient input overlap with SSH upserts in " + mode);
    check(tree.querySelectorAll(".vrow").length <= 32, "Unbounded session viewport");
    return samples;
  } finally {
    if (host) {
      await composer.flush();
      dispose?.();
      host.remove();
    }
  }
}

export function connect(link: Link, hosts: string[], apply: (batch: Partial<Batch>) => void) {
  const pooled = new Map<string, Timings>();
  const coverage = new Map<string, ReturnType<typeof overlaps>>();
  const errors = { browser: 0, rejection: 0 };
  window.addEventListener("error", () => { errors.browser++; });
  window.addEventListener("unhandledrejection", () => { errors.rejection++; });
  let seedBytes = 0;

  async function seed() {
    for await (const { frame: { seq, upserts }, bytes } of receive(link, "seed")) {
      seedBytes += bytes;
      const computer = hosts[seq];
      check(upserts.length === 500 && upserts.every((r, i) => r.computer === computer
        && r.key === "run:" + (seq * 500 + i)), "Invalid SSH seed");
      apply({ upserts, groups: upserts.map(({ key }, i) => ({ computer, key, group: "p" + i, rank: (seq + 1) * 1024 })) });
      if (seq % 4 === 3) await afterNextPaint();
    }
  }

  async function phase(name: Phase, enabled: boolean, tree: HTMLElement, view: HTMLElement | null, pair: number) {
    let packets = 0, rows = 0, bytes = 0, first = 0, last = 0, setupMs = 0, senderMs = 0;
    const applyMs: number[] = [], lagMs: number[] = [];
    const trace = { batches: [] as BatchStamp[], navigation: [] as InputStamp[], typing: [] as InputStamp[] };
    let interaction: Promise<Timings[]> | undefined;
    const count = name === "reconnecting" ? 80 : 100;
    const tick = () => packets;
    for await (const packet of receive(link, name)) {
      const frame = packet.frame;
      const arrival = performance.now();
      if (!packets) { first = arrival; setupMs = packet.relayMs; }
      packets++;
      bytes += packet.bytes;
      rows += frame.upserts.length;
      last = arrival;
      senderMs = frame.elapsedMs;
      lagMs.push(arrival - first - senderMs);
      check(frame.upserts.length === count && frame.upserts.every((row, h) => row.computer === hosts[h]),
        "Missing synthetic peer");
      const start = performance.now();
      apply({ computers: frame.computers, upserts: frame.upserts });
      const end = performance.now();
      applyMs.push(end - start);
      if (link.balanced) trace.batches.push([arrival - first, start - first, end - first, senderMs, packet.relayMs - setupMs]);
      check(filterCounts().all === 50000 && filterCounts().background === frame.background,
        "Stale counts after SSH upserts");
      check(!view || view.textContent?.includes(String(frame.background)), "Stale live extension badge");
      check(frame.upserts.every(({ computer, key, row }) =>
        catalog.rows[rowId(computer, key)]?.backgroundJobs === row.background), "Lost row update");
      if (!interaction) {
        interaction = (async () => [
          await inputs("navigation", tree, first, link, tick, pair, trace.navigation),
          await inputs("typing", tree, first, link, tick, pair, trace.typing),
        ])();
        void interaction.catch(() => {}); // Awaited below after the finite stream.
      }
      await wait(0); // Yield to input even when a read contains several frames.
    }
    const [navigation, typing] = await interaction!;
    check(senderMs >= link.seconds * 1000 - 250 && last - first >= link.seconds * 850, "Buffered SSH trial");
    const measurements = { navigation, typing };
    for (const mode of ["navigation", "typing"] as const) {
      const samples = measurements[mode];
      const id = [enabled, name, mode].join("/");
      const all = pooled.get(id) ?? timings();
      for (const metric of Object.keys(all) as (keyof Timings)[]) all[metric].push(...samples[metric]);
      pooled.set(id, all);
      if (link.balanced) {
        const totals = coverage.get(id) ?? { inputs: 0, dueDuringApply: 0, applyBeforeFrame: 0 };
        const current = overlaps(trace[mode], trace.batches);
        totals.inputs += current.inputs;
        totals.dueDuringApply += current.dueDuringApply;
        totals.applyBeforeFrame += current.applyBeforeFrame;
        coverage.set(id, totals);
      }
    }
    return { phase: name, packets, rows, bytes, setupMs, senderMs, receiveMs: last - first,
      relativeLagMs: summarize(lagMs), applyMs: summarize(applyMs),
      navigationMs: describe(navigation), typingMs: describe(typing), trace: link.balanced ? trace : undefined };
  }

  function summary() {
    check(!errors.browser && !errors.rejection, "Uncaught browser error");
    const comparisons = ["live", "reconnecting", "restored"].flatMap(phase =>
      ["navigation", "typing"].map(mode => {
        const [disabled, enabled] = [false, true].map(on => describe(pooled.get([on, phase, mode].join("/"))!));
        const deltaPct = (enabled.nextFrame.p95 / disabled.nextFrame.p95 - 1) * 100;
        const overlap = link.balanced ? {
          disabled: coverage.get([false, phase, mode].join("/"))!,
          enabled: coverage.get([true, phase, mode].join("/"))!,
        } : undefined;
        if (overlap) check(overlap.disabled.inputs === 216 && overlap.enabled.inputs === 216
          && disabled.nextFrame.count === 216 && enabled.nextFrame.count === 216, "Incomplete balanced comparison");
        return { phase, mode, disabled, enabled, overlap, deltaPct, withinFivePercent: deltaPct <= 5 };
      }));
    return { transport: "Mac SSH stdio to Linux WebKitGTK", seedBytes, phaseSeconds: link.seconds,
      inputSchedule: link.balanced ? "stratified" : "fixed", errors, comparisons };
  }
  return { seed, phase, idle: async () => (await request(link, "idle")).json(), summary };
}
