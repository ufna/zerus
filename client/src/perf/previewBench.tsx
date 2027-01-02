import { render } from "solid-js/web";
import { catalog, rowId } from "../store/catalog";
import { projectListFixture } from "../store/projectListFixture";
import type { ActivitySource } from "../store/activitySource";
import type { ActivityEvent, Batch } from "../types";
import { ActivityView } from "../ui/sessions/Activity";
import { loadMarkdown } from "../ui/sessions/markdown";

const frame = () => new Promise(resolve => requestAnimationFrame(resolve));

// Keep the target near the end of the arrival order. Only unrelated
// catalog rows change. No native file or media service is connected.
export async function previewBench(apply: (part: Partial<Batch>) => void) {
  const prefix = 50_000, step = 256, pages = 12;
  const { initial, rows } = projectListFixture(prefix + pages * step, 2);
  const target = rows[prefix - 1];
  const id = rowId(target.computer, target.key);
  const messages: ActivityEvent[] = Array.from({ length: 4 }, (_, i) => ({
    seq: i + 1, type: "AgentMessage", source: "codex_transcript",
    detail: `Result [preview](file${i}.png)`, at: 1_793_000_000 + i,
  }));
  const source: ActivitySource = {
    target: () => ({ id }), events: () => messages, readOnly: true, loaded: () => true,
    summary: () => undefined, loadingOlder: () => false, loadOlder() {},
    olderDone: () => true, ended: () => false, error: () => undefined,
  };
  await loadMarkdown();
  apply({ ...initial, replaces: [{ computer: "", rows: rows.slice(0, prefix) }], groups: initial.groups.slice(0, prefix) });
  const root = document.getElementById("root")!;
  root.style.width = "1300px";
  render(() => <div class="detail"><div class="work"><div class="work-main">
    <div class="activity-wrap" style="height:760px"><ActivityView source={source} /></div>
  </div></div></div>, root);
  for (let i = 0; i < 12; i++) await frame();
  const tiles = Array.from(root.querySelectorAll(".media-tile"));
  if (tiles.length !== messages.length || !root.querySelector(".sp-scroll .vrow")) throw new Error("Missing previews or list");
  const append = [];
  for (let start = prefix; start < rows.length; start += step) {
    const update = { upserts: rows.slice(start, start + step), groups: initial.groups.slice(start, start + step) };
    const before = performance.now();
    apply(update);
    append.push(performance.now() - before);
    await frame();
    if (tiles.some(tile => !tile.isConnected)) throw new Error("Preview remounted");
  }
  if (catalog.order.length !== rows.length) throw new Error("Incomplete catalog");
  return { harness: "Catalog pages with Activity previews", platform: {}, samples: { append },
    result: { prefix, step, pages, tiles: tiles.length, rows: catalog.order.length } };
}
