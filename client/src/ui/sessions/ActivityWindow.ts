import { createMemo, type Accessor } from "solid-js";
import { selected, subagentOpen } from "../../store/ui";
import { activity } from "../../store/session";
import { computerFresh } from "../../store/catalog";
import { ACTIVITY_WINDOW_LIMIT, activityHistogram } from "../../extensions/activityBreakdown";
import { messageRole } from "./transcript";

// One projection for the current detail frame. Only the host sees events.
export function createActivityWindow(enabled: Accessor<boolean>) {
  const s = selected;
  const inspection = () => activity.target()?.id === s()?.key ? activity.currentSummary() : undefined;
  // The host can keep a previous transcript visible across reconnects and
  // resumes. Only the current parent observation can back package counters.
  const observed = (field: "task_lists" | "subagents" | "events") => {
    const row = s();
    if (!row?.runId || !row.conversationId || row.archiveId || subagentOpen() || !computerFresh(row.computer)) return;
    const state = inspection();
    if (state?.run_id !== row.runId || state.conversation_id !== row.conversationId ||
        (row.sessionId && state.session_id !== row.sessionId) || state.stream_truncated === true ||
        (Array.isArray(state.stream_truncated) && state.stream_truncated.includes(field))) return;
    return { row, state };
  };
  // A state or catalog update alone need not scan the same event window
  // again. The active follow is stable until the host changes the source.
  const historyScope = createMemo(() => {
    if (!enabled()) return;
    const data = observed("events");
    if (!data || data.row.state === "archived" || data.row.status === "offline") return;
    const target = activity.target();
    if (target?.runId === data.row.runId && target?.conversationId === data.row.conversationId) return target;
  });
  const liveScope = createMemo(() => {
    const scope = historyScope();
    if (scope && activity.loaded() && !activity.hasNewerNative()) return scope;
  });
  const histogram = createMemo(() => {
    const scope = liveScope();
    if (!scope) return;
    const events = activity.events();
    // Keep a verified empty selection distinct from a missing observation.
    // Never seek older events to obtain a denominator.
    return activityHistogram(events.length, index => {
      const event = events[index];
      if (!event || event.inherited_from !== undefined ||
          (event.run_id !== undefined && event.run_id !== scope.runId) ||
          (event.conversation_id !== undefined && event.conversation_id !== scope.conversationId)) return;
      // Some providers carry their final reply on Stop. Use the same
      // distinction as Activity without passing a message to the processor.
      if (event.type === "Stop" && messageRole(event) === "assistant") return "AgentMessage";
      return event.type;
    }) ?? { total: 0, byKind: new Map<string, number>(), truncated: events.length > ACTIVITY_WINDOW_LIMIT };
  });
  return { inspection, observed, historyScope, histogram };
}
