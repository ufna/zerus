import { For, Show, batch, createContext, createEffect, createMemo, onCleanup, useContext } from "solid-js";
import type { ComposerView, WaitingMessage } from "../../types";
import { composer } from "../../store/composer";
import { draftKey } from "../../store/draftKeys";
import { now, selected, subagentOpen, setSubagentOpen, setDetailTab } from "../../store/ui";
import { tr } from "../../i18n";
import { Icon } from "../lib/icons";
import { clockOf, dayMonth, zonedTimeOf } from "../lib/dates";
import { terminalWait, type Session } from "./types";
import { QUEUED_ORIGINAL_LIMIT, requestQueuedOriginalJump, sameQueueSelection, type QueuedOriginal, type QueuedOriginalJump } from "./queued-original-navigation";

type IndexRow = { original: QueuedOriginal; text: string; at?: Date; state: WaitingMessage["state"] | "terminal" | "earlier" | "new-turn" };

export const queuedDate = (at?: number) =>
  at !== undefined && at > 0 && at < 253_402_300_800 ? new Date(at * 1000) : undefined;

/** A bounded projection of the current native view, never retained delivery state. */
export function inspectorQueueRows(session: Session | undefined, view: ComposerView | null | undefined,
  waiting: readonly WaitingMessage[], opening: boolean, child: string | undefined): IndexRow[] {
  if (!session || session.archiveId || session.state === "archived" || !session.runId || !session.conversationId
    || !view?.loaded || opening || child || view.subagent) return [];
  const key = draftKey({ computer: session.computer, key: session.catalogKey, name: session.name,
    session_id: session.sessionId ?? null, archive_id: null });
  if (view.key !== key) return [];
  const bounded = waiting.slice(0, QUEUED_ORIGINAL_LIMIT);
  const held = terminalWait(session, bounded[0]);
  return bounded.filter(row => !!row.request_id && !row.target_changed && row.run_id === session.runId
    && row.conversation_id === session.conversationId && bounded.filter(other => other.request_id === row.request_id).length === 1)
    .map(row => ({ original: { sessionKey: session.key, draftKey: key, handle: view.handle,
      runId: session.runId!, conversationId: session.conversationId!, requestId: row.request_id },
      text: row.text ?? row.preview, at: queuedDate(row.queued_at),
      state: held && row === bounded[0] ? "terminal"
        : held && row.state === "waiting" ? "earlier"
        : row.new_turn && row.state === "waiting" ? "new-turn" : row.state }));
}
const stateLabel = (state: IndexRow["state"]) => state === "terminal" ? tr("Waiting for Terminal")
  : state === "earlier" ? tr("Waiting for the first message")
  : state === "new-turn" ? tr("Waiting for a new turn") : state === "unknown" ? tr("Delivery not confirmed")
  : state === "reserved" ? tr("Sending…") : state === "failed" ? tr("Not sent") : tr("Waiting");

/** One selection and navigation guard for the Activity and inspector shortcuts. */
export function createQueueIndex(previewing: () => boolean) {
  // Keep the focused row mounted through draft edits and unrelated view refreshes.
  const rows = createMemo<IndexRow[]>((previous) => {
    const next = inspectorQueueRows(selected(), composer.view(), composer.waitingMessages(), composer.opening(), subagentOpen());
    return next.map(row => previous.find(old => old.original.requestId === row.original.requestId
      && sameQueueSelection(old.original, row.original) && old.state === row.state
      && old.text === row.text && old.at?.getTime() === row.at?.getTime()) ?? row);
  }, []);
  let jump: QueuedOriginalJump | undefined;
  const current = (original: QueuedOriginal) => !previewing() && rows().some(row => row.original.requestId === original.requestId
    && sameQueueSelection(row.original, original));
  createEffect(() => {
    rows(); const preview = previewing();
    if (jump && (preview || !current(jump.original))) jump.cancel();
  });
  onCleanup(() => jump?.cancel());
  const open = (original: QueuedOriginal) => {
    if (!current(original)) return;
    batch(() => {
      jump?.cancel();
      jump = requestQueuedOriginalJump(original, () => current(original));
      if (jump) { setSubagentOpen(undefined); setDetailTab("activity"); }
    });
  };
  // Editing or reordering a message preserves its enqueue time. A legacy
  // queue with a missing timestamp cannot establish the oldest wait.
  const oldest = createMemo(() => {
    const times = rows().map(row => row.at?.getTime() ?? NaN);
    const at = Math.min(...times);
    return Number.isFinite(at) ? new Date(at) : undefined;
  });
  const today = createMemo(() => new Date(now() * 1000), undefined,
    { equals: (a, b) => a?.toDateString() === b.toDateString() });
  const time = (at: Date) => at.toDateString() === today().toDateString() ? clockOf(at)
    : `${dayMonth(at, at.getFullYear() !== today().getFullYear())} ${clockOf(at)}`;
  const oldestTime = createMemo(() => {
    const at = oldest();
    return at && time(at);
  });
  const since = () => { const stamp = oldestTime(); return stamp && tr("since %1", stamp); };
  const paused = () => rows()[0]?.state === "failed" || rows()[0]?.state === "unknown";
  const attention = () => paused() || rows()[0]?.state === "terminal";
  return { rows, open, previewing, oldestTime, since, time, paused, attention };
}

export const QueueIndex = createContext<ReturnType<typeof createQueueIndex>>();

export function ActivityQueueSummary() {
  const queue = useContext(QueueIndex)!;
  const label = () => queue.paused() ? tr("Queue paused")
    : queue.attention() ? tr("Waiting for Terminal") : tr("Queued in Zerus");
  const hint = () => [`${label()} (${queue.rows().length})`, queue.since(), tr("Show first message")].filter(Boolean).join(" ");
  return <Show when={queue.rows()[0]}>{first =>
    <button type="button" class="act-queue-summary" classList={{ attention: queue.attention() }}
      disabled={queue.previewing()} title={hint()} aria-label={hint()} onClick={() => queue.open(first().original)}>
      <Icon name={queue.attention() ? "circle-alert" : "clock"} size={14} />
      <span class="ell">{label()}</span><strong>{queue.rows().length}</strong>
      <Show when={queue.since()}>{since => <span class="queue-since">{since()}</span>}</Show>
    </button>
  }</Show>;
}

export function InspectorQueue() {
  const queue = useContext(QueueIndex)!;
  const rows = queue.rows;
  return <Show when={rows().length}>
    <section class="icard queue-index" data-queue-index aria-label={tr("Queued in Zerus")}>
      <header class="icard-head">
        <span class="icard-title">{tr("Queued in Zerus")}</span><strong>{rows().length}</strong>
        <Show when={queue.since()}>{since => <span class="queue-since">{since()}</span>}</Show>
      </header>
      <ol>
        <For each={rows()}>{(row, index) => {
          const text = () => row.text || tr("Message with files");
          const attention = () => index() === 0 && queue.attention();
          const state = () => stateLabel(row.state);
          const action = () => attention() && queue.paused() ? tr("Review first message") : tr("Show in Activity");
          const stamp = () => row.at && queue.time(row.at);
          return <li data-queue-request={row.original.requestId}>
            <button type="button" class="queue-index-row" classList={{ attention: attention() }} disabled={queue.previewing()}
              title={action()} aria-label={[`${index() + 1}`, state(), stamp(), action(), text()].filter(Boolean).join(" — ")}
              onClick={() => queue.open(row.original)}>
              <span class="queue-index-number">{index() + 1}</span>
              <span class="queue-index-meta">
                <span class="queue-index-state"><Show when={attention()}><Icon name="circle-alert" size={14} /></Show>{state()}</span>
                <Show when={row.at}>{at =>
                  <time dateTime={at().toISOString()} title={zonedTimeOf(at())}>{stamp()}</time>
                }</Show>
              </span>
              <span class="queue-index-link">
                <Show when={attention() && queue.paused()}><span>{action()}</span></Show>
                <Icon name="arrow-up-right" size={14} />
              </span>
              <span class="irow-val">{text()}</span>
            </button>
          </li>;
        }}</For>
      </ol>
    </section>
  </Show>;
}
