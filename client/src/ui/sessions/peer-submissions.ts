import type { Session } from "./types";
import { receiptUuid } from "./pending-answers";
import { parseActivityReference } from "./activity-reference";
import { toolPreview } from "./transcript";

interface Submission {
  request_id?: unknown;
  run_id?: unknown;
  conversation_id?: unknown;
  submitted_at?: unknown;
  sender?: unknown;
  transport?: unknown;
  native_queued_message_id?: unknown;
  native_queue_state?: unknown;
  shared_terminal?: unknown;
  preview?: unknown;
}

function submission(value: Submission | undefined, run: string, conversation: string, isCodex: boolean) {
  if (!value || value.run_id !== run || value.conversation_id !== conversation
    || !receiptUuid(value.request_id)
    || typeof value.submitted_at !== "number" || !(value.submitted_at > 0 && value.submitted_at <= 8.64e12)
    || typeof value.sender !== "string" || !value.sender) return;
  const nativeId = isCodex && value.transport === "codex_queue" && receiptUuid(value.native_queued_message_id)
    ? value.native_queued_message_id : undefined;
  const codex = !!nativeId;
  const preview = codex && typeof value.preview === "string" && value.preview.length <= 64 * 1024
    && value.preview.trim() ? value.preview : "";
  return { at: value.submitted_at, sender: value.sender, codex, preview, request: value.request_id,
    nativeId,
    queued: codex && value.native_queue_state === "queued", shared: value.shared_terminal === true };
}

/** The last input and the live queue can overlap. A later answer replaces
 * the last-input marker without consuming an earlier peer message. */
export function peerSubmissions(session: Session, summary: Record<string, unknown>) {
  if (session.archiveId || session.state === "archived" || !session.runId || !session.conversationId
    || summary.run_id !== session.runId || summary.conversation_id !== session.conversationId) return [];
  const rows = new Map<string, NonNullable<ReturnType<typeof submission>>>();
  if (summary.previous_message_pending === true) {
    const last = submission(summary.pending_zerus_submission as Submission, session.runId, session.conversationId, session.cmd === "codex");
    if (last) rows.set(last.request, last);
  }
  const queued = summary.queued_zerus_submissions;
  if (session.cmd === "codex" && Array.isArray(queued) && queued.length <= 100) {
    for (const raw of queued) {
      const row = submission(raw, session.runId, session.conversationId, true);
      if (row?.queued && !rows.get(row.request)?.queued) rows.set(row.request, row);
    }
  }
  return [...rows.values()].sort((a, b) => b.at - a.at);
}

export function submissionExcerpt(text: string, sender?: string) {
  // The inspector already names the sender. Skip only a matching transport header.
  const header = sender && /^From (\S+) (zerus:\/\/session\?\S+)\r?\n/.exec(text.slice(0, 5120));
  if (header && header[1] === sender && parseActivityReference(header[2])?.name === sender
    && text.length > header[0].length) text = text.slice(header[0].length);
  // A pasted session reference can fill the entire first line. Only shorten
  // it in the excerpt. The selectable body is always literal text.
  return toolPreview(text.slice(0, 5120).replace(/zerus:\/\/session\?[a-zA-Z0-9._~%=&-]+/g, uri => {
    const link = uri.replace(/\.+$/, "");
    const tag = parseActivityReference(link)?.name.split("/").pop();
    return (tag ? `@${tag}` : "zerus://…") + uri.slice(link.length);
  }));
}
