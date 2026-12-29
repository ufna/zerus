import type { Session } from "./types";

export const GENUI = "\ue200genui\ue202";
export type Attachment =
  | { kind: "automation"; id: string }
  | { kind: "task-list" }
  | { kind: "unsupported" };

const taskId = (id: unknown): id is string => typeof id === "string" && /^Automation_[a-zA-Z0-9_-]{1,128}$/.test(id);
const object = (obj: unknown): obj is Record<string, unknown> => !!obj && typeof obj === "object" && !Array.isArray(obj);

/** Untrusted message text can refer to an ID. It never supplies status, links or actions. */
export function attachment(raw: string): Attachment {
  const unsupported = { kind: "unsupported" } as const;
  if (raw.length > 8192) return unsupported;
  try {
    const data: unknown = JSON.parse(raw.slice(GENUI.length, -1));
    if (!object(data) || Object.keys(data).length !== 1) return unsupported;
    const ref = data.display_automation;
    if (object(ref) && taskId(ref.automation_id)) return { kind: "automation", id: ref.automation_id };
    if (object(data.list_automations) && !Object.keys(data.list_automations).length) return { kind: "task-list" };
  } catch { /* Preserve malformed payloads as inert source behind a disclosure. */ }
  return unsupported;
}

export interface RecordedTask {
  id: string;
  title: string;
  status: "scheduled" | "paused" | "completed" | "unknown";
  recorded: number;
  next?: number;
  last?: number;
  repeating?: boolean;
}

type Scope = Pick<Session, "agent" | "sessionId" | "runId" | "conversationId">;
export function taskScope(row?: Scope, summary?: Record<string, unknown>) {
  return row?.agent === "codex" && !!row.runId && !!row.conversationId
    && summary?.run_id === row.runId && summary.conversation_id === row.conversationId
    && (!row.sessionId || summary.session_id === row.sessionId);
}

const time = (ms: unknown) => typeof ms === "number" && Number.isSafeInteger(ms) && ms > 0 && ms < 253402300800000 ? ms : undefined;

/** Display-only observations from the matching host inspection, newest first. */
export function recordedTasks(row?: Scope, summary?: Record<string, unknown>): Map<string, RecordedTask> {
  const records = new Map<string, RecordedTask>();
  const rows = summary?.codex_automations;
  if (!taskScope(row, summary) || !Array.isArray(rows) || rows.length > 32) return records;
  for (const raw of rows) {
    if (!object(raw)) continue;
    const { id, title, status } = raw;
    const recorded = time(raw.recorded_ms);
    if (!recorded || !taskId(id) || records.has(id) || typeof title !== "string" || title.length > 512
        || !title.trim() || /[\p{Cc}\p{Cs}\p{Bidi_Control}\u2028\u2029]/u.test(title)) continue;
    records.set(id, { id, title, recorded, next: time(raw.next_ms), last: time(raw.last_ms),
      repeating: typeof raw.repeating === "boolean" ? raw.repeating : undefined,
      status: status === "scheduled" || status === "paused" || status === "completed" ? status : "unknown" });
  }
  return records;
}
