import { MentionText } from "./ActivityLink";
import { For, Show, createEffect, createMemo, createSignal, createUniqueId, on, onCleanup, useContext } from "solid-js";
import { convertFileSrc } from "@tauri-apps/api/core";
import { copyVerbatim, inTauri } from "../../bridge";
import { composer, MAX_PIXELS, MAX_TEXT_BYTES, TOO_LONG } from "../../store/composer";
import { selected } from "../../store/ui";
import { chord } from "../../store/shortcuts";
import { tr, trNoop } from "../../i18n";
import type { QueueBinding } from "../../types";
import { TextArea } from "../lib/TextField";
import { AGENT_LABEL, Icon } from "../lib/icons";
import { OutgoingMessage } from "./Activity";
import { DeliveryHeader, OutboxActions, OutboxScope } from "./OutboxMessage";
import { createAgentQueue, partitionQueue } from "./agent-queue";
import { QueueIndex } from "./queue-index-context";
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
  const [copyState, setCopyState] = createSignal<"copied" | "failed">();
  let reset: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;
  onCleanup(() => { disposed = true; clearTimeout(reset); });
  const copy = async () => {
    const text = raw();
    if (!text) return;
    const result = await copyVerbatim(text).then(() => "copied" as const, () => "failed" as const);
    if (disposed) return;
    clearTimeout(reset);
    setCopyState(result);
    reset = setTimeout(() => setCopyState(undefined), 2500);
  };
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
  return <li class="queue-local" data-waiting-id={props.row.request_id}
    data-editable={binding() ? "" : undefined} data-blocked={props.row.blockedBy ? "" : undefined}>
    <div class="queue-meta">
      <span class="queue-position">{props.index + 1}</span>
      <DeliveryHeader outbox={props.row} />
    </div>
    <Show when={props.native}><span class="queue-origin">{tr("Queued in %1", AGENT_LABEL[selected()!.agent])}</span></Show>
    <Show when={editing()} fallback={<div class="queue-copy wrap-pre">{props.row.text ?? props.row.preview}</div>}>
      <TextArea class="queue-edit" aria-label={tr("Edit queued message")} value={text()} readOnly={stale()}
        ref={el => queueMicrotask(() => el.isConnected && el.focus())}
        onInput={e => setText(e.currentTarget.value)}
        onKeyDown={e => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setEditing(undefined); } }} />
      <Show when={stale() || tooLong()}><p role="status" class="act-error">
        {stale() ? tr("The queue changed. Review the current messages before trying again.") : tr(TOO_LONG)}
      </p></Show>
      <div class="queue-edit-actions">
        <button type="button" class="btn small" onClick={() => setEditing(undefined)}>{tr("Cancel")}</button>
        <button type="button" class="btn primary small" disabled={locked() || stale() || tooLong()
          || text() === raw() || (!text().trim() && !props.row.attachments?.length)}
          onClick={() => change("edit")}>{tr("Save")}</button>
      </div>
    </Show>
    <WaitingFiles row={props.row} />
    <Show when={copyState() === "failed"}><p role="alert" class="act-error">{tr("The clipboard is unavailable")}</p></Show>
    <Show when={!editing()}>
      <OutboxActions item={props.row} panel>
        <Show when={props.row.discard && raw()}>
          <button type="button" class="icon-btn" classList={{ copied: copyState() === "copied" }}
            title={copyState() === "copied" ? tr("Copied") : tr("Copy text")} aria-label={tr("Copy text")}
            onClick={() => void copy()}><Icon name={copyState() === "copied" ? "check" : "copy"} size={16} /></button>
        </Show>
        <Show when={binding()}>
          <button type="button" class="icon-btn" title={tr("Edit")} aria-label={tr("Edit")}
            disabled={locked() || props.row.text === undefined}
            onClick={() => { setText(raw()); setEditing(binding()); }}><Icon name="pencil" size={16} /></button>
          <For each={[-1, 1]}>{offset => {
            const label = offset < 0 ? tr("Move up") : tr("Move down");
            return <button type="button" class="icon-btn" title={label} aria-label={label}
              disabled={locked() || !move(offset)} onClick={() => change(offset < 0 ? "earlier" : "later")}>
              <Icon name={offset < 0 ? "arrow-up" : "arrow-down"} size={16} />
            </button>;
          }}</For>
        </Show>
      </OutboxActions>
    </Show>
  </li>;
}

/** A read-through index of the selected Activity, never a second delivery queue. */
export function QueuePanel(props: { button?: (element: HTMLButtonElement) => void }) {
  const owner = useContext(OutboxScope);
  const [open, setOpen] = createSignal(false);
  const titleId = createUniqueId();
  let anchor!: HTMLButtonElement;
  let panel: HTMLDialogElement | undefined;
  const close = (focus: boolean) => {
    if (!open()) return;
    panel?.close();
    setOpen(false);
    if (focus) anchor.focus({ preventScroll: true });
  };
  createEffect(() => {
    if (!open() || !panel) return;
    const dialog = panel;
    dialog.showModal();
    onCleanup(() => { if (dialog.open) dialog.close(); });
  });
  const selection = createMemo(() => JSON.stringify([selected()?.key, selected()?.runId, selected()?.conversationId,
    composer.view()?.handle, composer.opening()]));
  createEffect(on(selection, () => close(false), { defer: true }));
  const { current, provider, connectInbox } = useContext(QueueIndex)?.agent ?? createAgentQueue();
  if (owner?.inbox) connectInbox(owner.inbox);
  const pending = createMemo(() => partitionQueue(current() ? owner?.rows() ?? [] : [], provider()?.items ?? []));
  const waiting = () => pending().local;
  const count = () => waiting().length + pending().native.length;
  const title = () => tr("Queue (%1)", count());
  const paused = () => {
    const first = waiting()[0];
    if (!first) return;
    if (first.discard) return {
      title: first.target_changed ? tr("Messages from a previous run") : tr("Session stopped"),
      text: first.state === "unknown"
        ? tr("Check Activity for the first message. Remove old messages here to send your draft.")
        : tr("Remove old messages here to send your draft. Nothing will be sent automatically."),
    };
    if ((first.state === "unknown" || first.state === "failed") && waiting().length > 1) return {
      title: tr("Queue paused"),
      text: tr("Review the first message before the others can be sent."),
    };
  };
  const removed = (id: string) => {
    if (!open() || owner?.rows().some(row => row.request_id === id)) return;
    if (!count()) close(true);
    else panel?.querySelector<HTMLButtonElement>(".queue-close")?.focus({ preventScroll: true });
  };
  const hint = () => {
    const q = provider()?.screen;
    const keys = q?.can_send_now ? chord("queue.sendNow") : undefined;
    const text = q ? queueHint(q.hint, q.can_send_now) : "";
    return keys ? `${text} (${keys})` : text;
  };
  return <>
    <button ref={el => { anchor = el; props.button?.(el); }} type="button" class="tchip cmp-queue" classList={{ accent: count() > 0, on: open(),
      warn: waiting().some(row => row.terminal_wait || row.state === "unknown" || row.state === "failed") }}
      aria-label={title()} title={title()} aria-expanded={open()} aria-haspopup="dialog"
      onClick={() => open() ? close(true) : setOpen(true)}>
      <Icon name="clock" size={14} /><b>{count()}</b>
    </button>
    <Show when={open()}>
      <dialog ref={panel} class="dlg queue-pop" aria-labelledby={titleId} data-shortcut-context="none"
        onCancel={e => { e.preventDefault(); close(true); }}
        onKeyDown={e => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(true); } }}>
        <div class="dlg-head queue-title">
          <h2 id={titleId}><Icon name="clock" size={18} />{tr("Queue")}<span aria-live="polite">{count()}</span></h2>
          <button type="button" class="icon-btn queue-close" aria-label={tr("Close")} onClick={() => close(true)}><Icon name="x" size={18} /></button>
        </div>
        <div class="queue-scroll">
          <Show when={paused()}>{info => <div class="queue-notice" role="status">
            <Icon name="circle-alert" size={17} />
            <div><b>{info().title}</b><p>{info().text}</p></div>
          </div>}</Show>
          <Show when={!count() && !provider()?.screen}><div class="att-empty">{tr("No pending messages")}</div></Show>
          <Show when={waiting().length}>
            <OutboxScope.Provider value={{ rows: () => owner?.rows() ?? [], removed, leave: () => close(false) }}>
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
                    <Show when={item.sender}>{sender => <span class="act-queue-source"><MentionText text={tr("Sender shown by agent: %1", sender())} links={item.mentions} /></span>}</Show>
                    <span class="act-queue-time">{item.at || tr("Queue time unavailable")}</span>
                    <Show when={item.inbox?.state === "not_delivered"}>{tr("Not delivered")}</Show>
                  </div>
                  <OutgoingMessage item={item} scope={provider()?.scope} session={provider()?.scope ? selected() : undefined} />
                </div>}</For>
              </div>
            </div>
          </Show>
        </div>
      </dialog>
    </Show>
  </>;
}
