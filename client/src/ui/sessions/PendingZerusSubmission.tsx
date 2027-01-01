import { MentionText } from "./ActivityLink";
import { Show, createMemo, createSignal, createUniqueId } from "solid-js";
import { activity } from "../../store/session";
import { now, selected } from "../../store/ui";
import { tr } from "../../i18n";
import { Icon } from "../lib/icons";
import { parseActivityReference } from "./activity-reference";
import { timeText, toolPreview } from "./transcript";
import { pendingAnswers, receiptUuid, type AnswerSnapshot } from "./pending-answers";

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

function waitTime(at: number) {
  const seconds = Math.max(0, Math.floor(now() - at));
  return seconds >= 3600 ? tr("%1 h %2 m", Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60)
    : tr("%1 m %2 s", Math.floor(seconds / 60), String(seconds % 60).padStart(2, "0"));
}

function MessagePreview(props: { text: string; question?: string }) {
  const [expanded, setExpanded] = createSignal(false);
  const id = createUniqueId();
  // A pasted session reference can fill the entire first line. Only shorten
  // it in the excerpt. The selectable body is always literal text.
  const excerpt = () => toolPreview(props.text.replace(/zerus:\/\/session\?[a-zA-Z0-9._~%=&-]+/g, uri => {
    const link = uri.replace(/\.+$/, "");
    const tag = parseActivityReference(link)?.name.split("/").pop();
    return (tag ? `@${tag}` : "zerus://…") + uri.slice(link.length);
  }));
  return <div class="act-submission-preview">
    <button type="button" aria-expanded={expanded()} aria-controls={id} onClick={() => setExpanded(open => !open)}>
      <Icon name="chevron-right" size={14} />
      <span>{props.question ? expanded() ? tr("Hide answer") : tr("Show answer")
        : expanded() ? tr("Hide message") : tr("Show message")}</span>
      <Show when={!expanded()}><span class="ell">{excerpt()}</span></Show>
    </button>
    <div id={id} class="act-submission-body" hidden={!expanded()} tabindex="0">
      <Show when={expanded()}>
        <Show when={props.question}><b>{tr("Question")}</b><p>{props.question}</p><b>{tr("Your answer")}</b></Show>
        {props.text}
      </Show>
    </div>
  </div>;
}

/** An optional answer leaves the editable card before Codex records it.
 * Keep its receipt independent of the next form and the ordinary send queue. */
export function PendingQuestionAnswers() {
  const snapshot = createMemo<AnswerSnapshot | undefined>(previous => {
    const session = selected(), target = activity.target();
    if (!session || target?.id !== session.key || target.key !== session.catalogKey || target.computer !== session.computer) return;
    return pendingAnswers(session, activity.currentSummary(), previous);
  });
  const [chosen, choose] = createSignal<string>();
  const answers = () => snapshot()?.answers ?? [];
  const index = createMemo(() => Math.max(0, answers().findIndex(a => a.request === chosen())));
  const current = () => answers()[index()];
  const compacting = () => activity.currentSummary()?.phase === "compacting";
  return <Show when={current()}>{entry => (
    <aside class="act-zerus-submission is-codex-queue act-pending-answer" aria-label={tr("Answer submitted")}>
      <span class="act-submission-status">
        <Icon name="clock" size={14} />
        <strong role="status">{compacting() ? tr("Answer submitted. Waiting for Codex to finish compacting.")
          : tr("Answer submitted. Waiting for Codex to record it.")}</strong>
      </span>
      <time datetime={new Date(entry().at * 1000).toISOString()}>{timeText(entry().at)}</time>
      <Show when={answers().length > 1}>
        <span class="act-submission-status">
          <button type="button" class="icon-btn small" aria-label={tr("Previous answer")} disabled={!index()}
            onClick={() => choose(answers()[index() - 1].request)}><Icon name="chevron-left" size={13} /></button>
          {tr("%1 of %2", index() + 1, answers().length)}
          <button type="button" class="icon-btn small" aria-label={tr("Next answer")} disabled={index() + 1 >= answers().length}
            onClick={() => choose(answers()[index() + 1].request)}><Icon name="chevron-right" size={13} /></button>
        </span>
      </Show>
      <Show keyed when={entry().request}>
        {_request => <MessagePreview text={entry().answer} question={entry().question} />}
      </Show>
    </aside>
  )}</Show>;
}

function submission(value: Submission | undefined, run: string, conversation: string, isCodex: boolean) {
  if (!value || value.run_id !== run || value.conversation_id !== conversation
    || !receiptUuid(value.request_id)
    || typeof value.submitted_at !== "number" || !(value.submitted_at > 0 && value.submitted_at <= 8.64e12)
    || typeof value.sender !== "string" || !value.sender) return;
  const codex = isCodex && value.transport === "codex_queue" && receiptUuid(value.native_queued_message_id);
  const preview = codex && typeof value.preview === "string" && value.preview.length <= 64 * 1024
    && value.preview.trim() ? value.preview : "";
  return { at: value.submitted_at, sender: value.sender, codex, preview, request: value.request_id,
    queued: codex && value.native_queue_state === "queued", shared: value.shared_terminal === true };
}

/** The last input and the live queue can overlap. A later answer replaces
 * the last-input marker without consuming an earlier peer message. */
export function PendingZerusSubmission() {
  const receipts = createMemo(() => {
    const session = selected(), target = activity.target(), summary = activity.currentSummary();
    if (!session || session.archiveId || !target || target.id !== session.key
      || target.key !== session.catalogKey || target.computer !== session.computer
      || !session.runId || summary?.run_id !== session.runId
      || !session.conversationId || summary.conversation_id !== session.conversationId) return [];
    const rows = new Map<string, NonNullable<ReturnType<typeof submission>>>();
    if (summary.previous_message_pending === true) {
      const last = submission(summary.pending_zerus_submission as Submission, session.runId, session.conversationId, session.cmd === "codex");
      if (last) rows.set(last.request, last);
    }
    const queued = summary.queued_zerus_submissions;
    if (session.cmd === "codex" && Array.isArray(queued) && queued.length <= 100) {
      for (const raw of queued) {
        const row = submission(raw, session.runId, session.conversationId, true);
        if (row?.queued && !rows.has(row.request)) rows.set(row.request, row);
      }
    }
    return [...rows.values()].sort((a, b) => b.at - a.at);
  });
  const [chosen, choose] = createSignal<string>();
  const index = createMemo(() => Math.max(0, receipts().findIndex(r => r.request === chosen())));
  const receipt = () => receipts()[index()];
  return <Show when={receipt()}>{(entry) => (
    <aside class="act-zerus-submission" classList={{ "is-codex-queue": entry().codex }} aria-label={tr("Pending Zerus submission")}>
      <Show when={entry().codex}>
        <span class="act-submission-status">
          <Icon name="clock" size={14} />
          <strong role="status">{entry().queued ? tr("Queued in Codex") : tr("Accepted into the Codex queue")}</strong>
          <Show when={entry().queued}><span role="timer" class="tabular">{waitTime(entry().at)}</span></Show>
        </span>
      </Show>
      <time datetime={new Date(entry().at * 1000).toISOString()}>{entry().codex
        ? timeText(entry().at) : tr("Zerus submission recorded at %1", timeText(entry().at))}</time>
      <Show when={receipts().length > 1}>
        <span class="act-submission-status">
          <button type="button" class="icon-btn small" aria-label={tr("Newer queued message")} disabled={!index()}
            onClick={() => choose(receipts()[index() - 1].request)}><Icon name="chevron-left" size={13} /></button>
          {tr("%1 of %2", index() + 1, receipts().length)}
          <button type="button" class="icon-btn small" aria-label={tr("Older queued message")} disabled={index() + 1 >= receipts().length}
            onClick={() => choose(receipts()[index() + 1].request)}><Icon name="chevron-right" size={13} /></button>
        </span>
      </Show>
      <span><MentionText text={tr("Sender declared as %1", entry().sender)} links={[{ name: entry().sender }]} /></span>
      <Show when={entry().codex}>
        <span class="act-submission-reason">{!entry().queued
          ? tr("Waiting for confirmation that the agent received the message.")
          : entry().shared
            ? tr("Several conversations share this terminal. The agent will get the message on its next turn in this conversation.")
            : tr("The agent will get the message on its next turn.")}</span>
        <Show keyed when={entry().preview && entry().request}>
          {_request => <MessagePreview text={entry().preview} />}
        </Show>
      </Show>
    </aside>
  )}</Show>;
}
