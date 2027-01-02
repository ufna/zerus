import { For, Show, batch, createComputed, createEffect, createMemo, createSignal, on, onCleanup, onMount, useContext } from "solid-js";
import type { ComposerView, WaitingMessage } from "../../types";
import { composer } from "../../store/composer";
import { draftKey } from "../../store/draftKeys";
import { now, selected, subagentOpen, setSubagentOpen, setDetailTab } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { motionReduced } from "../motion";
import { tr } from "../../i18n";
import { AGENT_LABEL, AgentGlyph, Icon } from "../lib/icons";
import { createAgentQueue, partitionQueue } from "./agent-queue";
import { QueueIndex, queuedDate } from "./queue-index-context";
import { submissionExcerpt } from "./peer-submissions";
import type { AgentMessage } from "./queue-message";
import { clockOf, dayMonth, zonedTimeOf } from "../lib/dates";
import { terminalWait, type Session } from "./types";
import { QUEUED_ORIGINAL_LIMIT, requestQueuedOriginalJump, sameQueueSelection, type QueuedOriginal, type QueuedOriginalJump, type QueueSelection } from "./queued-original-navigation";

type IndexRow = { original: QueuedOriginal; text: string; at?: Date; state: WaitingMessage["state"] | "terminal" | "earlier" | "new-turn" };

function queueSelection(session: Session | undefined, view: ComposerView | null | undefined,
  opening: boolean, child: string | undefined): QueueSelection | undefined {
  if (!session || session.archiveId || session.state === "archived" || !session.runId || !session.conversationId
    || !view?.loaded || opening || child || view.subagent) return;
  const key = draftKey({ computer: session.computer, key: session.catalogKey, name: session.name,
    session_id: session.sessionId ?? null, archive_id: null });
  if (view.key !== key) return;
  return { sessionKey: session.key, draftKey: key, handle: view.handle,
    runId: session.runId, conversationId: session.conversationId };
}

/** A bounded projection of the current native view, never retained delivery state. */
function inspectorQueueRows(session: Session, selection: QueueSelection, waiting: readonly WaitingMessage[]): IndexRow[] {
  const bounded = waiting.slice(0, QUEUED_ORIGINAL_LIMIT);
  const held = terminalWait(session, bounded[0]);
  return bounded.filter(row => !!row.request_id && !row.target_changed && row.run_id === session.runId
    && row.conversation_id === session.conversationId && bounded.filter(other => other.request_id === row.request_id).length === 1)
    .map(row => ({ original: { ...selection, requestId: row.request_id },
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
  const agent = createAgentQueue();
  const selection = createMemo(() => queueSelection(selected(), composer.view(), composer.opening(), subagentOpen()),
    undefined, { equals: (a, b) => b ? sameQueueSelection(a, b) : !a });
  const pending = createMemo(() => partitionQueue(selection() ? composer.waitingMessages() : [], agent.provider()?.items ?? []));
  // Keep the focused row mounted through draft edits and unrelated view refreshes.
  const rows = createMemo<IndexRow[]>((previous) => {
    const scope = selection(), session = selected();
    if (!scope || !session) return [];
    const next = inspectorQueueRows(session, scope, pending().local);
    return next.map(row => previous.find(old => old.original.requestId === row.original.requestId
      && sameQueueSelection(old.original, row.original) && old.state === row.state
      && old.text === row.text && old.at?.getTime() === row.at?.getTime()) ?? row);
  }, [], { equals: (a, b) => a.length === b.length && a.every((row, i) => row === b[i]) });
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
  return { rows, selection, open, previewing, oldestTime, since, time, paused, attention,
    agent, native: () => pending().native };
}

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

// Keep only the disappearing rows for a short visual transition. Counts,
// navigation and accessible list membership always use the live originals.
function queueMotion(queue: ReturnType<typeof createQueueIndex>) {
  type Slot = { original: QueuedOriginal; entering: boolean };
  const [shown, setShown] = createSignal<Slot[]>([]);
  const enabled = createMemo(() => !motionReduced() && !pageHidden());
  createComputed(on([queue.rows, queue.selection, enabled], ([rows, scope, animate], previous) => {
    const continuous = !!scope && sameQueueSelection(previous?.[1], scope);
    const moving = continuous && animate && !!previous?.[2];
    const before = continuous ? shown() : [];
    const next = rows.map(({ original }) =>
      before.find(slot => slot.original.requestId === original.requestId) ?? { original, entering: moving });
    if (moving) {
      let exits = 0;
      before.forEach((slot, i) => {
        if (exits < QUEUED_ORIGINAL_LIMIT && !next.includes(slot)) {
          next.splice(i, 0, slot);
          exits++;
        }
      });
    }
    setShown(next);
  }));
  function present(slot: Slot) {
    const [opening, setOpening] = createSignal(slot.entering);
    const position = createMemo(() => queue.rows().findIndex(row => row.original.requestId === slot.original.requestId));
    const leaving = () => position() < 0;
    // The slot survives delivery state changes, including during an entrance.
    const row = createMemo<IndexRow>(last => queue.rows()[position()] ?? last);
    onMount(() => {
      if (!opening()) return;
      let frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => setOpening(false)); });
      onCleanup(() => cancelAnimationFrame(frame));
    });
    createEffect(() => {
      if (!leaving()) return;
      const timer = setTimeout(() => setShown(list => list.filter(item => item !== slot)), 200);
      onCleanup(() => clearTimeout(timer));
    });
    return { row, position, leaving, collapsed: () => leaving() || (opening() && enabled()) };
  }
  return { shown, present };
}

export function InspectorQueue() {
  const queue = useContext(QueueIndex)!;
  const rows = queue.rows;
  const motion = queueMotion(queue);
  const agentScope = createMemo(() => {
    const s = selected();
    if (s && !queue.previewing() && queue.native().length) return JSON.stringify([s.key, s.runId, s.conversationId, s.agent]);
  });
  const empty = () => queue.selection() ? tr("Empty") : composer.opening() ? tr("Loading…") : tr("Unavailable");
  return <>
    <section class="icard queue-index" data-queue-index aria-label={tr("Zerus queue")}>
      <header class="icard-head">
        <span class="icard-title">{tr("Zerus queue")}</span>
        <Show when={queue.selection()}><strong>{rows().length}</strong></Show>
        <Show when={rows().length ? queue.since() : empty()}>{label => <span class="queue-since">{label()}</span>}</Show>
      </header>
      <ol>
        <For each={motion.shown()}>{slot => {
          const { row, leaving, position, collapsed } = motion.present(slot);
          const number = createMemo<number>(last => leaving() ? last : position() + 1, 0);
          const text = () => row().text || tr("Message with files");
          const review = () => number() === 1 && (row().state === "failed" || row().state === "unknown");
          const attention = () => review() || (number() === 1 && row().state === "terminal");
          const state = () => stateLabel(row().state);
          const action = () => review() ? tr("Review first message") : tr("Show in Activity");
          const stamp = () => { const at = row().at; return at && queue.time(at); };
          return <li data-queue-request={leaving() ? undefined : slot.original.requestId}
            classList={{ collapsed: collapsed() }} aria-hidden={leaving() || undefined} inert={leaving()}>
            <div class="queue-index-clip">
              <button type="button" class="queue-index-row" classList={{ attention: attention() }} disabled={leaving() || queue.previewing()}
                title={action()} aria-label={[`${number()}`, state(), stamp(), action(), text()].filter(Boolean).join(" — ")}
                onClick={() => queue.open(slot.original)}>
                <span class="queue-index-number">{number()}</span>
                <span class="queue-index-meta">
                  <span class="queue-index-state"><Show when={attention()}><Icon name="circle-alert" size={14} /></Show>{state()}</span>
                  <Show when={row().at}>{at =>
                    <time dateTime={at().toISOString()} title={zonedTimeOf(at())}>{stamp()}</time>
                  }</Show>
                </span>
                <span class="queue-index-link">
                  <Show when={review()}><span>{action()}</span></Show>
                  <Icon name="arrow-up-right" size={14} />
                </span>
                <span class="irow-val">{text()}</span>
              </button>
            </div>
          </li>;
        }}</For>
      </ol>
    </section>
    <Show keyed when={agentScope()}>{_scope =>
      <InspectorAgentQueue agent={selected()!.agent} />
    }</Show>
  </>;
}

/** Reading a native message must never offer, edit or interrupt it. */
function InspectorAgentQueue(props: { agent: Session["agent"] }) {
  const queue = useContext(QueueIndex)!;
  const rows = queue.native;
  const title = () => tr("Queued in %1", AGENT_LABEL[props.agent]);
  const [collapsed, setCollapsed] = createSignal(false);
  const oldest = createMemo(() => queuedDate(rows()[0]?.queuedAt));
  const byId = createMemo(() => {
    // Anonymous terminal rows have only a position. A replacement at that
    // position must not inherit expansion, even when the screen ID is reused.
    const screen = queue.agent.provider()?.screen;
    return new Map(rows().map(row => [screen ? JSON.stringify([row.id, row.sender, row.body]) : row.id, row]));
  });
  return <section class="icard queue-index agent-queue" classList={{ closed: collapsed() }}
    data-agent-queue aria-label={title()}>
    <header class="icard-head">
      <button type="button" class="icard-toggle" aria-expanded={!collapsed()} onClick={() => setCollapsed(v => !v)}>
        <AgentGlyph agent={props.agent} size={16} />
        <span class="icard-title">{title()}</span>
        <strong>{rows().length}</strong>
        <Icon name="chevron-down" size={14} class="icard-chev" />
        <Show when={oldest()}>{at => <span class="queue-since" title={zonedTimeOf(at())}>{tr("since %1", queue.time(at()))}</span>}</Show>
      </button>
    </header>
    <Show when={!collapsed()}>
      <ol class="agent-queue-list">
        <For each={[...byId().keys()]}>{(id, index) =>
          <AgentQueueRow item={byId().get(id)!} number={index() + 1} />
        }</For>
      </ol>
    </Show>
  </section>;
}

function AgentQueueRow(props: { item: AgentMessage; number: number }) {
  const [expanded, setExpanded] = createSignal(false);
  const sender = () => props.item.sender;
  const failed = () => props.item.inbox?.state === "not_delivered";
  const text = () => props.item.body || (props.item.attachments?.length ? tr("Message with files") : tr("Preview unavailable"));
  const excerpt = createMemo(() => submissionExcerpt(text(), sender()));
  return <li><div class="queue-index-clip">
    <button type="button" class="queue-index-row" classList={{ attention: failed() }}
      aria-expanded={expanded()} onClick={() => setExpanded(v => !v)}>
      <span class="queue-index-number">{props.number}</span>
      <span class="queue-index-meta">
        <span class="queue-index-state ell" title={sender() && tr("Sender declared as %1", sender()!)}>
          {failed() ? tr("Not delivered") : sender()?.split("/").pop() || tr("Queued")}
        </span>
        <Show when={props.item.attachments?.length}><Icon name="paperclip" size={13} /></Show>
        <Show when={props.item.at}>{at => <time>{at()}</time>}</Show>
      </span>
      <span class="queue-index-link"><Icon name={expanded() ? "chevron-down" : "chevron-right"} size={14} /></span>
      <Show when={!expanded()}><span class="irow-val">{excerpt()}</span></Show>
    </button>
    <Show when={expanded()}>
      <div class="agent-queue-body" tabindex="0">
        <Show when={sender()}>{name => <div class="dim">{tr("Sender declared as %1", name())}</div>}</Show>
        {text()}
        <For each={props.item.attachments}>{file => <div class="dim"><Icon name="paperclip" size={13} /> {file.caption}</div>}</For>
      </div>
    </Show>
  </div></li>;
}
