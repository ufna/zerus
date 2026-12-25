import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";
import { MAX_TOOL_MEDIA, permitsToolMedia, TOOL_MEDIA_SCAN } from "../ui/sessions/media";
import { TOOL_GROUP_LIMIT, type ToolEvent } from "../ui/sessions/types";
import { toolMediaProcessor, type ActivityRevision, type HistoryGap } from "./activity";
import { extensionEnabled } from "./registry";

export interface ToolHistoryResult {
  readonly identity: ActivityRevision;
  readonly coverage: { readonly scope: "tool-group"; readonly results: number; readonly gaps: readonly HistoryGap[] };
  readonly media: readonly string[];
}

const { id } = toolMediaProcessor;
let warned = false;

// One queue for this consumer across mounted rows, including measurement
// windows. One page per row per frame, round-robin. No timer per session,
// backlog for unmounted rows, or cache of transcript text.
const PAGE = 8;
const MAX_WAITING = 64;
const PAGES_PER_FRAME = 4;
const waiting = new Set<() => boolean>();
let frame: number | undefined;
function schedule() {
  if (waiting.size && frame === undefined) frame = requestAnimationFrame(drain);
}
function drain() {
  frame = undefined;
  const start = performance.now();
  for (const step of [...waiting].slice(0, PAGES_PER_FRAME)) {
    if (!waiting.delete(step)) continue;
    if (step()) waiting.add(step);
    if (performance.now() - start >= 4) break;
  }
  schedule();
}

/** Host only. Read dependencies before queueing but leave output in the
 * event store until a page is admitted. No callback reaches a processor. */
export function createToolHistory(
  source: Accessor<symbol | undefined>,
  events: Accessor<readonly ToolEvent[] | undefined>,
  excerpt: Accessor<boolean>,
): Accessor<ToolHistoryResult | undefined> {
  const row = Symbol();
  let revision = 0;
  const request = createMemo(() => {
    if (!extensionEnabled(id)) return;
    const owner = source();
    if (!owner) return;
    const group = events();
    if (!group?.length) return;
    const eligible = group.slice(0, TOOL_GROUP_LIMIT).flatMap(event => {
      const tool = event.resultTool;
      return tool !== undefined && permitsToolMedia(tool)
        ? [{ tool: tool.slice(0, 256), read: event.detail }] : [];
    });
    if (!eligible.length) return;
    const identity: ActivityRevision = Object.freeze({ source: owner, row, revision: ++revision });
    const gaps: HistoryGap[] = [];
    if (excerpt()) gaps.push("excerpt");
    if (group.length > TOOL_GROUP_LIMIT) gaps.push("events");
    return { identity, eligible, gaps };
  });
  const [result, setResult] = createSignal<ToolHistoryResult>();
  onCleanup(() => setResult(undefined));
  createEffect(() => {
    const current = request();
    setResult(undefined);
    if (!current) return;
    const { identity, eligible, gaps } = current;
    let offset = 0, remaining = TOOL_MEDIA_SCAN, live = true;
    const media: string[] = [];
    const valid = () => live && extensionEnabled(id) && request() === current;
    const finish = (gap?: HistoryGap) => {
      if (!valid()) return;
      if (gap) gaps.push(gap);
      setResult({ identity, coverage: { scope: "tool-group", results: offset, gaps }, media });
    };
    const step = () => {
      if (!valid()) return false;
      try {
        const first = offset, results = [];
        while (offset < eligible.length && offset - first < PAGE && remaining) {
          const { tool, read } = eligible[offset++];
          const output = read();
          if (!valid()) return false;
          const detail = output.slice(0, remaining);
          remaining -= detail.length;
          results.push({ tool, detail });
          if (detail.length < output.length || (!remaining && offset < eligible.length)) gaps.push("text");
        }
        const more = offset < eligible.length && remaining > 0;
        const paths = toolMediaProcessor.process({ identity, offset: first, results, more, gaps: [...gaps] });
        for (const path of paths.slice(0, MAX_TOOL_MEDIA)) {
          if (!media.includes(path)) media.push(path);
          if (media.length === MAX_TOOL_MEDIA) break;
        }
        if (!valid()) return false;
        if (media.length === MAX_TOOL_MEDIA) finish("output");
        else if (more) return true;
        else finish();
      } catch {
        media.length = 0;
        if (!warned) { warned = true; console.warn("Activity history processor failed", id); }
        finish("failure");
      }
      return false;
    };
    if (waiting.size >= MAX_WAITING) return finish("overload");
    waiting.add(step);
    schedule();
    onCleanup(() => {
      live = false;
      waiting.delete(step);
      if (!waiting.size && frame !== undefined) {
        cancelAnimationFrame(frame);
        frame = undefined;
      }
    });
  });
  // A reactive scope change must hide a previous result even before effects run.
  return () => result()?.identity === request()?.identity ? result() : undefined;
}
