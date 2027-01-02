import { createMemo, createSignal, onCleanup } from "solid-js";
import { composer } from "../../store/composer";
import { draftKey } from "../../store/draftKeys";
import { activity } from "../../store/session";
import { selected, subagentOpen } from "../../store/ui";
import type { WaitingMessage } from "../../types";
import { nativePending, queuePresentation, type AgentMessage } from "./queue-message";
import type { ActivityItem } from "./types";

/** The inspector and the composer dialog read the same live sources. Never
 * promote a historical receipt or an unconfirmed submission to a queue row. */
export function createAgentQueue() {
  const [readInbox, setReadInbox] = createSignal<() => ActivityItem[]>();
  // OpenCode's Activity projection already reconciles removals and files.
  // Borrow its accessor only while its composer owns the queue controls.
  function connectInbox(read: () => ActivityItem[]) {
    setReadInbox(() => read);
    onCleanup(() => setReadInbox(current => current === read ? undefined : current));
  }
  const current = createMemo(() => {
    const s = selected(), view = composer.view();
    if (!s || subagentOpen() || s.archiveId || s.state === "archived" || !view?.loaded || view.subagent || composer.opening()
      || view.key !== draftKey({ computer: s.computer, key: s.catalogKey, name: s.name, session_id: s.sessionId ?? null, archive_id: null })) return;
    return view;
  });
  const provider = createMemo(() => {
    const s = selected(), view = current(), target = activity.target(), state = activity.currentSummary();
    if (!s || s.archiveId || s.state === "archived" || subagentOpen() || view?.inspect_error
      || s.status === "offline" || !s.runId || !s.conversationId
      || target?.id !== s.key || target.key !== s.catalogKey || target.computer !== s.computer) return;
    const queue = view?.queue;
    const live = state?.run_id === s.runId && state.conversation_id === s.conversationId;
    const inbox = activity.currentInbox();
    const rows = live ? nativePending(s, view, state, inbox.size ? readInbox()?.() ?? [] : [], inbox) : [];
    // The terminal and structured projection can describe the same queue.
    // Prefer exact IDs. Never infer which request an anonymous line represents.
    const screen = !rows.length && queue?.id && queue.run_id === s.runId && state?.run_id === s.runId
      && !!queue.conversation_id && queue.conversation_id === state.conversation_id ? queue : undefined;
    const display = screen && view ? queuePresentation(screen, s, view, target, state, false) : undefined;
    const scope = live ? { computer: s.computer, name: s.name, conversation_id: s.conversationId, archive_id: null } : undefined;
    return { screen, items: display?.items ?? rows, scope: display ? display.scope : scope };
  }, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  return { current, provider, connectInbox };
}

export function partitionQueue<T extends WaitingMessage>(local: readonly T[], native: AgentMessage[]) {
  const accepted = new Set(native.map(row => row.id));
  // During handoff both snapshots can own one original. Keep an unresolved
  // local review visible even when the provider already lists its ID.
  const review = new Set(local.filter(row => row.state === "unknown" && !row.target_changed
    && accepted.has(`local-${row.request_id}`)).map(row => `local-${row.request_id}`));
  return {
    local: local.filter(row => row.target_changed || review.has(`local-${row.request_id}`) || !accepted.has(`local-${row.request_id}`)),
    native: native.filter(row => !review.has(row.id)),
    review,
  };
}
