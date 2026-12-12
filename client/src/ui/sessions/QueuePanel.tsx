import { For, Show, createEffect, createMemo, createSignal, on, useContext } from "solid-js";
import { convertFileSrc } from "@tauri-apps/api/core";
import { inTauri } from "../../bridge";
import { composer, MAX_PIXELS, MAX_TEXT_BYTES, TOO_LONG } from "../../store/composer";
import { activity } from "../../store/session";
import { draftKey } from "../../store/draftKeys";
import { selected } from "../../store/ui";
import { chord } from "../../store/shortcuts";
import { tr, trNoop } from "../../i18n";
import type { QueueBinding } from "../../types";
import { TextArea } from "../lib/TextField";
import { AGENT_LABEL, Icon } from "../lib/icons";
import { OutgoingMessage } from "./Activity";
import { ChipPopover } from "./ChipPopover";
import { OutboxActions, OutboxHeader, OutboxScope } from "./OutboxMessage";
import { nativePending, queuePresentation } from "./queue-message";
import type { OutboxItem } from "./types";

const SEND_HINTS = [
  trNoop("Send the queued messages now"),
  trNoop("Steer the agent with the queued messages now"),
  trNoop("Interrupt the current turn and send pending messages now"),
];
const TERMINAL_HINTS = [
  trNoop("Use Terminal to edit or submit these queued follow-ups"),
  trNoop("Return Terminal to an empty input before sending the queue now"),
];

function queueHint(hint: string, canSendNow: boolean): string {
  const source = (canSendNow ? SEND_HINTS : TERMINAL_HINTS).find((known) => known === hint);
  if (source) return tr(source);
  return canSendNow ? hint : tr("Check Terminal for the queued messages.");
}

function WaitingFiles(props: { row: OutboxItem }) {
  return <For each={props.row.attachments}>{(file, index) => {
    const preview = () => props.row.previews?.[index()];
    const image = () => {
      const size = preview()?.image_size;
      if (!size || size.width * size.height > MAX_PIXELS || !inTauri()) return;
      return convertFileSrc(`waiting/${props.row.handle}/${props.row.request_id}/${index()}`, "zerus-file");
    };
    return <div class="queue-file">
      <Show when={image()} fallback={<Icon name="paperclip" size={15} />}>{src =>
        <img loading="lazy" src={src()} alt={file.name} />}</Show>
      <div><b>{file.reference} {file.name}</b> {tr("%1 KiB", Math.max(1, Math.ceil(file.bytes / 1024)))}
        <Show when={preview()?.excerpt}>{excerpt => <pre class="queue-excerpt">{excerpt()}</pre>}</Show>
      </div>
    </div>;
  }}</For>;
}

/** Keyed by request, so delivery refreshes cannot replace the text being edited. */
function WaitingRow(props: { row: OutboxItem; index: number; native: boolean }) {
  const [editing, setEditing] = createSignal<QueueBinding>();
  const [text, setText] = createSignal("");
  const raw = () => props.row.original_text ?? props.row.text ?? "";
  const binding = () => props.row.state === "waiting" ? props.row.binding : undefined;
  const stale = () => JSON.stringify(editing()) !== JSON.stringify(binding());
  const locked = () => composer.operationLocked() || !binding();
  const tooLong = createMemo(() => new TextEncoder().encode(text()).length > MAX_TEXT_BYTES);
  const position = () => binding()?.queue.findIndex(([id]) => props.row.request_id === id) ?? -1;
  const move = (offset: number) => position() >= 0 && binding()?.queue[position() + offset]?.[1] === "waiting";
  const change = (kind: "earlier" | "later" | "edit") => {
    const proof = kind === "edit" ? editing() : binding();
    const row = props.row;
    if (!proof || locked() || proof.queue[position()]?.[0] !== row.request_id
      || (kind === "edit" ? stale() : !move(kind === "earlier" ? -1 : 1))) return;
    void composer.removeWaiting(row.handle, row.request_id, { kind: "change", binding: proof,
      action: kind === "edit" ? { kind, text: text() } : { kind } });
  };
  return <li class="queue-local" data-waiting-id={props.row.request_id}>
    <header><span>{props.index + 1}</span><OutboxHeader item={props.row} /></header>
    <Show when={props.native}><b>{tr("Queued in %1", AGENT_LABEL[selected()!.agent])}</b></Show>
    <Show when={editing()} fallback={<div class="queue-copy wrap-pre">{props.row.text ?? props.row.preview}</div>}>
      <TextArea class="queue-edit" aria-label={tr("Edit queued message")} value={text()} readOnly={stale()}
        ref={el => queueMicrotask(() => el.isConnected && el.focus())}
        onInput={e => setText(e.currentTarget.value)}
        onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); setEditing(undefined); } }} />
      <Show when={stale() || tooLong()}><p role="status" class="act-error">
        {stale() ? tr("The queue changed. Review the current messages before trying again.") : tr(TOO_LONG)}
      </p></Show>
      <div class="act-local-actions">
        <button type="button" class="btn small" onClick={() => setEditing(undefined)}>{tr("Cancel")}</button>
        <button type="button" class="btn primary small" disabled={locked() || stale() || tooLong()
          || text() === raw() || (!text().trim() && !props.row.attachments?.length)}
          onClick={() => change("edit")}>{tr("Save")}</button>
      </div>
    </Show>
    <WaitingFiles row={props.row} />
    <Show when={!editing()}>
      <div class="queue-row-actions">
        <Show when={binding()}>
          <button type="button" class="btn small" disabled={locked() || props.row.text === undefined}
            onClick={() => { setText(raw()); setEditing(binding()); }}>{tr("Edit")}</button>
          <For each={[-1, 1]}>{offset => {
            const label = offset < 0 ? tr("Move up") : tr("Move down");
            return <button type="button" class="icon-btn small" title={label} aria-label={label}
              disabled={locked() || !move(offset)} onClick={() => change(offset < 0 ? "earlier" : "later")}>
              <Icon name={offset < 0 ? "arrow-up" : "arrow-down"} size={14} />
            </button>;
          }}</For>
        </Show>
        <OutboxActions item={props.row} />
      </div>
    </Show>
  </li>;
}

/** A read-through index of the selected Activity, never a second delivery queue. */
export function QueuePanel() {
  const owner = useContext(OutboxScope);
  const [open, setOpen] = createSignal(false);
  const [keyboard, setKeyboard] = createSignal(false);
  let anchor!: HTMLButtonElement;
  const close = (focus: boolean) => { setOpen(false); if (focus) anchor.focus({ preventScroll: true }); };
  const selection = createMemo(() => JSON.stringify([selected()?.key, selected()?.runId, selected()?.conversationId,
    composer.view()?.handle, composer.opening()]));
  createEffect(on(selection, () => close(false), { defer: true }));
  const current = createMemo(() => {
    const s = selected(), view = composer.view();
    if (!s || s.archiveId || s.state === "archived" || !view?.loaded || view.subagent || composer.opening()
      || view.key !== draftKey({ computer: s.computer, key: s.catalogKey, name: s.name, session_id: s.sessionId ?? null, archive_id: null })) return;
    return view;
  });
  const provider = createMemo(() => {
    const s = selected(), view = current(), target = activity.target(), state = activity.currentSummary();
    if (!s || !view || view.inspect_error || s.status === "offline" || !s.runId || !s.conversationId
      || target?.id !== s.key || target.key !== s.catalogKey || target.computer !== s.computer) return;
    const queue = composer.queue();
    const live = state?.run_id === s.runId && state.conversation_id === s.conversationId;
    const inbox = activity.currentInbox();
    const rows = live ? nativePending(s, view, state, inbox.size ? owner?.inbox?.() ?? [] : [], inbox) : [];
    // The terminal and structured projection can describe the same queue.
    // Prefer exact IDs. Never infer which request an anonymous line represents.
    const screen = !rows.length && queue?.id && queue.run_id === s.runId && state?.run_id === s.runId
      && !!queue.conversation_id && queue.conversation_id === state.conversation_id ? queue : undefined;
    const display = screen ? queuePresentation(screen, s, view, target, state, false) : undefined;
    const scope = live ? { computer: s.computer, name: s.name, conversation_id: s.conversationId, archive_id: null } : undefined;
    return { screen, items: display?.items ?? rows, scope: display ? display.scope : scope };
  }, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const pending = createMemo(() => {
    const local = current() ? owner?.rows() ?? [] : [];
    const native = provider()?.items ?? [];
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
  });
  const waiting = () => pending().local;
  const count = () => waiting().length + pending().native.length;
  const title = () => tr("Queue (%1)", count());
  const hint = () => {
    const q = provider()?.screen;
    const keys = q?.can_send_now ? chord("queue.sendNow") : undefined;
    const text = q ? queueHint(q.hint, q.can_send_now) : "";
    return keys ? `${text} (${keys})` : text;
  };
  return <>
    <button ref={anchor} type="button" class="tchip cmp-queue" classList={{ accent: count() > 0, on: open(),
      warn: waiting().some(row => row.state === "unknown" || row.state === "failed") }}
      aria-label={title()} title={title()} aria-expanded={open()} aria-haspopup="dialog"
      onClick={e => { setKeyboard(e.detail === 0); setOpen(!open()); }}>
      <Icon name="clock" size={14} /><b>{count()}</b>
    </button>
    <ChipPopover fitComposer open={open()} anchor={anchor} label={tr("Queue")} width={428} keyboard={keyboard()} class="queue-pop" onClose={close}>
      <div class="att-head"><b aria-live="polite">{title()}</b>
        <button type="button" class="icon-btn small" aria-label={tr("Close")} onClick={() => close(true)}><Icon name="x" size={14} /></button>
      </div>
      <div class="queue-scroll">
        <Show when={!count() && !provider()?.screen}><div class="att-empty">{tr("No pending messages")}</div></Show>
        <Show when={waiting().length}>
          <OutboxScope.Provider value={{ rows: () => owner?.rows() ?? [], done: () => anchor.focus({ preventScroll: true }) }}>
            <ol>
              <For each={waiting().map(row => row.request_id)}>{(id, index) =>
                <WaitingRow index={index()} row={waiting().find(row => row.request_id === id)!} native={pending().review.has(`local-${id}`)} />}
              </For>
            </ol>
          </OutboxScope.Provider>
        </Show>
        <Show when={pending().native.length || provider()?.screen}>
          <div class="act-queue" role="region" aria-label={tr("Queued in agent")}>
            <div class="act-queue-head">
              <b>{tr("Queued in %1", AGENT_LABEL[selected()!.agent])}</b><span class="grow" />
              <Show when={provider()?.screen?.id} keyed>{id =>
                <button type="button" class="btn small" disabled={!provider()?.screen?.enabled} title={hint()}
                  onClick={() => {
                    const shown = provider()?.screen;
                    if (shown?.enabled && shown.id === id) void composer.sendNow(id);
                  }}>
                  {provider()?.screen?.label === "Sending…" ? tr("Sending…") : tr("Send queued messages now")}
                </button>}
              </Show>
            </div>
            <Show when={provider()?.screen && !provider()?.screen?.can_send_now}>
              <div class="act-queue-source">{hint()}</div>
            </Show>
            <div class="act-queue-text">
              <For each={pending().native}>{item => <div class="act-queue-message">
                <div class="act-queue-meta">
                  <Show when={item.sender}>{sender => <span class="act-queue-source">{tr("Sender shown by agent: %1", sender())}</span>}</Show>
                  <span class="act-queue-time">{item.at || tr("Queue time unavailable")}</span>
                  <Show when={item.inbox?.state === "not_delivered"}>{tr("Not delivered")}</Show>
                </div>
                <OutgoingMessage item={item} scope={provider()?.scope} session={provider()?.scope ? selected() : undefined} />
              </div>}</For>
            </div>
          </div>
        </Show>
      </div>
    </ChipPopover>
  </>;
}
