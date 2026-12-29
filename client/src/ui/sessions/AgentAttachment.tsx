import { createContext, createSignal, For, Show, useContext, type Accessor } from "solid-js";
import { tr } from "../../i18n";
import { dayMonth, clockOf, zonedTimeOf } from "../lib/dates";
import { Icon } from "../lib/icons";
import { copyText } from "./activity-menu";
import type { Attachment, RecordedTask } from "./genui";
import { SearchHighlight } from "./SearchHighlight";
import "../styles/agent-attachment.css";

type Tasks = ReadonlyMap<string, RecordedTask>;
export const AgentCards = createContext<Accessor<Tasks>>();

function stamp(ms: number) {
  const d = new Date(ms);
  const zoned = zonedTimeOf(d);
  return <time datetime={d.toISOString()} title={zoned}>{dayMonth(d, d.getFullYear() !== new Date().getFullYear())} {clockOf(d)} UTC{zoned.slice(-6)}</time>;
}

function status(task: RecordedTask) {
  switch (task.status) {
    case "scheduled": return tr("Scheduled");
    case "completed": return tr("Completed");
    case "paused": return tr("Paused");
    default: return tr("No data");
  }
}

/** Kept entirely in phrasing content so it can also appear mid-paragraph. */
export function ChatGPTTask(props: {
  id: string; task?: RecordedTask; query?: string; sidebar?: boolean; visit?: () => void;
}) {
  const [open, toggle] = createSignal(!!props.query && props.id.toLowerCase().includes(props.query.toLowerCase()));
  const title = () => props.task?.title ?? tr("ChatGPT task");
  const scheduled = () => props.task?.status === "completed" ? props.task.last : props.task?.next;
  return <span class="agent-attachment" data-status={props.task?.status} classList={{ expanded: open(), "in-panel": props.sidebar }}>
    <button type="button" class="agent-attachment-summary" aria-expanded={open()} onClick={() => toggle(!open())}>
      <span class="agent-attachment-icon"><Icon name="bell" size={16} /></span>
      <span class="agent-attachment-body">
        <span class="agent-attachment-title">{title()}<Show when={props.sidebar && !props.task}> #{props.id.slice(-6)}</Show></span>
        <Show when={props.task}>{task =>
          <span class="agent-attachment-meta">
            <Show when={scheduled()}>{ms => stamp(ms())}</Show>
            <Show when={!props.sidebar}><span>ChatGPT</span></Show>
          </span>}
        </Show>
        <Show when={props.task}>{task => <span class="agent-attachment-status"
          title={tr("Last recorded: %1", zonedTimeOf(new Date(task().recorded)))}>{status(task())}</span>}</Show>
      </span>
      <Icon name="chevron-right" class="agent-attachment-chevron" size={14} />
    </button>
    <Show when={open()}>
      <span class="agent-attachment-details">
        <Show when={props.task} fallback={<span>{tr("No status recorded")}</span>}>{task => <>
          <Show when={task().repeating !== undefined}><span>{task().repeating ? tr("Recurring task") : tr("One-time task")}</span></Show>
          <span>{tr("Last recorded")} {stamp(task().recorded)}</span>
          <Show when={task().last}>{last => <span>{tr("Last run")} {stamp(last())}</span>}</Show>
        </>}</Show>
        <span class="agent-attachment-id">
          <code><SearchHighlight text={props.id} query={props.query ?? ""} /></code>
          <button type="button" class="icon-btn small" title={tr("Copy task ID")} aria-label={tr("Copy task ID")}
            onClick={() => copyText(props.id)}><Icon name="copy" size={13} /></button>
        </span>
      </span>
    </Show>
    <Show when={props.visit}><button type="button" class="agent-attachment-visit" onClick={() => props.visit?.()}>
      <Icon name="arrow-up-right" size={13} />{tr("Show message")}
    </button></Show>
  </span>;
}

export function AgentAttachment(props: { card: Attachment; raw: string; query: string }) {
  const tasks = useContext(AgentCards);
  if (!tasks) return <SearchHighlight text={props.raw} query={props.query} />;
  const card = props.card;
  if (card.kind === "automation") return <ChatGPTTask id={card.id} task={tasks().get(card.id)} query={props.query} />;
  const list = card.kind === "task-list";
  const [open, toggle] = createSignal(false);
  return <span class="agent-attachment" classList={{ expanded: open() }}>
    <button type="button" class="agent-attachment-summary" aria-expanded={open()} onClick={() => toggle(!open())}>
      <Icon name={list ? "calendar" : "file-text"} size={16} />
      {list ? tr("ChatGPT tasks in this session") : tr("Attachment source")}
      <Icon name="chevron-right" class="agent-attachment-chevron" size={14} />
    </button>
    <Show when={open()}><span class="agent-attachment-details">
      <Show when={list} fallback={<code>{props.raw}</code>}>
        <For each={[...tasks().values()]} fallback={<span>{tr("No tasks recorded in this session.")}</span>}>
          {task => <ChatGPTTask id={task.id} task={task} sidebar />}
        </For>
      </Show>
    </span></Show>
  </span>;
}
