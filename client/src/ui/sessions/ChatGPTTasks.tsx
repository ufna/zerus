import { createMemo, For, Show } from "solid-js";
import { tr } from "../../i18n";
import { eventKey } from "../../store/activity";
import type { ActivityEvent } from "../../types";
import { GENUI, recordedTasks, taskScope, type RecordedTask } from "./genui";
import { automationIds, markdownReady } from "./markdown";
import { mergeMessages, mergeProvider, messageRole } from "./transcript";
import { InspectorCard } from "./InspectorCard";
import { ChatGPTTask } from "./AgentAttachment";
import type { Session } from "./types";

type TaskRow = { task?: RecordedTask; rowId?: string };

/** Only this session's bounded recent Activity. Never walk older pages or mix in
 * inherited messages, other computers, the user's examples or a child's work. */
export function sessionTasks(session: Session, summary: Record<string, unknown> | undefined, events: readonly ActivityEvent[]) {
  const rows = new Map<string, TaskRow>();
  if (!taskScope(session, summary)) return rows;
  const tasks = recordedTasks(session, summary);
  const recent = events.slice(-200);
  const references = (e?: ActivityEvent) => typeof e?.detail === "string" && e.detail.includes(GENUI);
  const mentions = (values: unknown) => Array.isArray(values) && values.slice(-100).some(references);
  if (recent.some(references) || mentions(summary?.provider_messages) || mentions(summary?.message_events)) {
    markdownReady();
    const messages = mergeProvider(mergeMessages(recent, summary), summary);
    for (let i = messages.length - 1; i >= 0 && rows.size < 32; i--) {
      const e = messages[i];
      if (!references(e) || e.inherited_from || messageRole(e) !== "assistant"
          || (e.type !== "AgentMessage" && e.type !== "Stop")
          || (e.run_id && e.run_id !== session.runId) || (e.conversation_id && e.conversation_id !== session.conversationId)) continue;
      for (const id of automationIds(e.detail!)) {
        if (!rows.has(id)) rows.set(id, { task: tasks.get(id), rowId: typeof e.activity_display_key === "string" ? e.activity_display_key : eventKey(e) });
        if (rows.size >= 32) break;
      }
    }
  }
  for (const [id, task] of tasks) if (!rows.has(id)) rows.set(id, { task });
  return rows;
}

export function ChatGPTTasks(props: { read(): ReturnType<typeof sessionTasks>; visit(rowId: string): void }) {
  const rows = createMemo(props.read);
  return <Show when={rows().size}>
    <InspectorCard id="plan-chatgpt-tasks" title={tr("ChatGPT tasks")} aside={<span class="dim" title={tr("Last recorded")}>{rows().size}</span>}>
      <For each={[...rows().keys()]}>{id => {
        const row = () => rows().get(id);
        return <ChatGPTTask sidebar id={id} task={row()?.task} visit={row()?.rowId ? () => {
          const current = row()?.rowId;
          if (current) props.visit(current);
        } : undefined} />;
      }}</For>
    </InspectorCard>
  </Show>;
}
