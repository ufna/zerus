import { tr } from "../../i18n";
import type { SearchContext, SearchHit, SearchNeighbour } from "../../store/content-search-model";
import { buildTranscript } from "./transcript";
import type { TranscriptItem } from "./types";

/**
 * A shown search hit's message as Activity renders it (ActivityView.cpp:664,
 * 1090; zerus-5wmh.13.17.5): the hit's own event through the transcript, so
 * a reply is Markdown with links and Copy as Markdown. An excerpt of a
 * longer message is marked, and offers no copy of the whole reply.
 */
export function searchHitItems(hit: SearchHit): TranscriptItem[] {
  // Use only the read-only preview fields. Do not copy hook tool arguments,
  // links to artifacts or native action handles into the preview.
  const event = hit.category === "tool" || hit.category === "output"
    ? { type: hit.category === "tool" ? "PreToolUse" : "PostToolUse", tool: hit.category === "tool" ? tr("Tool call") : tr("Tool output"),
        at: hit.at, detail: hit.event.detail, message_id: hit.message_id }
    : hit.event;
  return buildTranscript([event]).map((item) => (hit.content_truncated && item.kind !== "media" ? { ...item, excerpt: true } : item));
}

/** Returning from search stays available even if the live list is following. */
export function jumpButton(state: { following: boolean; unseen: number; searchShown: boolean }): { enabled: boolean; caption: string } {
  if (state.searchShown) return { enabled: true, caption: tr("Back to latest activity") };
  return {
    enabled: !state.following,
    caption: state.unseen > 0 ? tr("Jump to latest activity (%1 new)", state.unseen) : tr("Jump to latest activity"),
  };
}

/** Hosts return neighbours from the same history as the match. On older
 * hosts, only a unique exact event can anchor the loaded Activity fallback. */
export function searchContext(events: readonly SearchHit["event"][], hit: SearchHit): SearchContext | undefined {
  if (hit.context?.before.length || hit.context?.after.length) return hit.context;
  if (!hit.message_id || hit.content_truncated) return;
  let index = -1;
  for (let i = 0; i < events.length; ++i) {
    const event = events[i];
    if (event.message_id !== hit.message_id) continue;
    if (index >= 0 || event.agent_id || event.detail !== hit.event.detail) return;
    index = i;
  }
  if (index < 0) return;
  function neighbours(step: number) {
    const side: SearchNeighbour[] = [];
    for (let i = index + step; i >= 0 && i < events.length && Math.abs(i - index) <= 64 && side.length < 2; i += step) {
      const row = events[i];
      if (!row.detail || row.agent_id || row.origin || row.display || (row.turn_origin && row.turn_origin !== "user")) continue;
      const mine = row.type === "UserPromptSubmit" || row.type === "UserPromptQueued" || row.type === "TurnStarted";
      if (!mine && row.type !== "AgentMessage" && row.type !== "Stop") continue;
      if (row.message_id === hit.message_id || row.detail === hit.event.detail ||
          /^\s*<(?:zerus-message|teammate-message|task-notification|agent-message|subagent_notification|environment_context|system-reminder)/.test(row.detail)) continue;
      if (side.some(item => item.mine === mine && item.text === row.detail)) continue;
      // At most two UTF-16 code units per character. Avoid copying a whole
      // long message to produce the same excerpt as the host.
      const text = [...row.detail.slice(0, 2048)].slice(0, 1024).join("");
      side.push({ mine, at: row.at, text: text.length < row.detail.length ? text + "…" : text });
    }
    return step < 0 ? side.reverse() : side;
  }
  const before = neighbours(-1), after = neighbours(1);
  return before.length || after.length ? { before, after } : undefined;
}
