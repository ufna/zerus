import { For, Show, createSignal, createUniqueId, onCleanup } from "solid-js";
import { TextArea, TextInput } from "../lib/TextField";
import { ProviderDocument } from "./ProviderDocument";
import { ProviderGraph } from "./ProviderGraph";
import { inputLimit, orderedNodes, validInput, validView, type Choice, type InputEdit, type View } from "./view";
import "../styles/provider-views.css";

export type Translate = (source: string, ...args: (string | number)[]) => string;

type Props = {
  tr: Translate;
  view: View;
  command: (id: string, value?: string) => void;
  documentRecipient?: string;
  current?: () => boolean;
  article?: (element: HTMLElement) => void;
  initialNode?: string;
  onInspect?: (id: string) => void;
  busy?: boolean;
};

function Dependencies(props: { graph: NonNullable<View["graph"]>; tr: Translate }) {
  const tr = props.tr;
  const nodes = orderedNodes(props.graph)!;
  const positions = new Map(nodes.map((node, i) => [node.id, i + 1]));
  return <section class="provider-dependencies">
    <h4>{tr("Dependencies")}</h4>
    <ol>
      <For each={nodes}>{(node, index) =>
        <li>
          <strong><span>{index() + 1}</span> <bdi>{node.label}</bdi></strong>
          <Show when={node.after.length}>
            <div>{tr("Depends on")}
              <For each={node.after}>{key =>
                <span class="provider-edge">{positions.get(key)} <bdi>{nodes[positions.get(key)! - 1].label}</bdi></span>
              }</For>
            </div>
          </Show>
        </li>
      }</For>
    </ol>
  </section>;
}

function Entry(props: { input: string; label: string; choices?: Choice[]; edit?: InputEdit;
  busy?: boolean; submit: (value: string) => void; tr: Translate }) {
  const tr = props.tr;
  const initial = props.edit?.initial ?? "";
  const limit = props.edit?.max ?? inputLimit;
  const [value, setValue] = createSignal(initial);
  const ready = () => validInput(value(), props.edit) && (!props.choices || props.choices.some(item => item.value === value()));
  const invalid = () => !!value() && !ready();
  const error = createUniqueId();
  return <form data-provider-dirty={value() !== initial ? "" : undefined} onSubmit={event => {
    event.preventDefault();
    if (!props.busy && ready()) props.submit(value());
  }}>
    <label>
      <bdi>{props.input}</bdi>
      <Show when={props.choices} keyed fallback={
        <Show when={limit > inputLimit} fallback={
          <TextInput class="field" type="text" required autocomplete="off" disabled={props.busy}
            aria-invalid={invalid()} aria-describedby={invalid() ? error : undefined}
            value={value()} onInput={event => setValue(event.currentTarget.value)} />
        }>
          <TextArea class="field" rows={4} required autocomplete="off" disabled={props.busy}
            aria-invalid={invalid()} aria-describedby={invalid() ? error : undefined}
            value={value()} onInput={event => setValue(event.currentTarget.value)} />
        </Show>
      }>{choices =>
        <select class="field" required disabled={props.busy} value={value()}
          onChange={event => setValue(event.currentTarget.value)}>
          <option value="">—</option>
          <For each={choices}>{choice =>
            <option value={choice.value} dir="auto">{choice.label}</option>
          }</For>
        </select>
      }</Show>
    </label>
    <button class="btn" type="submit" disabled={props.busy || !ready()}><bdi>{props.label}</bdi></button>
    <Show when={invalid()}>
      <small role="alert" id={error}>
        {tr("Use up to %1 characters without leading or trailing spaces or formatting controls.", limit)}
      </small>
    </Show>
  </form>;
}

export function ProviderView(props: Props) {
  const heading = createUniqueId();
  return <Show when={validView(props.view, props.documentRecipient ? "page" : "tab") ? props.view : undefined} keyed>{view => {
    // A view is an immutable snapshot. Never send a queued event from an old
    // view through a new binding, even if its command ID and revision match.
    let active = true;
    onCleanup(() => { active = false; });
    const revision = view.revision;
    const command = props.command;
    const recipient = props.documentRecipient;
    const [editing, setEditing] = createSignal(false);
    const actions = view.actions.filter(action => action.id !== view.graphEdit?.action);
    const current = () => active && !props.busy && props.view === view && view.revision === revision &&
      (props.current?.() ?? true);
    return <article ref={element => props.article?.(element)}
      class="provider-view" aria-labelledby={heading} aria-busy={!!props.busy}>
      <h3 id={heading}><bdi>{view.title}</bdi></h3>
      <Show when={view.rows.length}>
        <dl>
          <For each={view.rows}>{row =>
            <div><dt><bdi>{row.label}</bdi></dt><dd><bdi>{row.value}</bdi></dd></div>
          }</For>
        </dl>
      </Show>
      <Show when={view.graph}>{graph =>
        <Show when={view.graphEdit} keyed fallback={<Dependencies tr={props.tr} graph={graph()} />}>{edit =>
          <ProviderGraph tr={props.tr} nodes={graph()} edit={edit} busy={props.busy}
            initialNode={props.initialNode} onInspect={props.onInspect}
            action={view.actions.find(action => action.id === edit.action)}
            editing={editing()} setEditing={setEditing} confirm={value => {
              if (edit.action && current() && editing()) command(edit.action, value);
            }} />
        }</Show>
      }</Show>
      <Show when={actions.length}>
        <div class="provider-actions">
          <For each={actions}>{action => {
            const { id, label, input, document } = action;
            if (document && input && recipient) {
              const { maxBytes } = document;
              return <ProviderDocument tr={props.tr} recipient={recipient} label={label} input={input} maxBytes={maxBytes}
                current={() => current() && !editing() && props.documentRecipient === recipient &&
                  view.actions.includes(action) && action.id === id && action.label === label && action.input === input &&
                  action.document === document && document.maxBytes === maxBytes}
                submit={value => command(id, value)} />;
            }
            return input
              ? <Entry tr={props.tr} input={input} label={label} choices={action.choices}
                  edit={action.edit} busy={props.busy || editing()}
                  submit={value => { if (current() && !editing()) command(id, value); }} />
              : <button class="btn" type="button" disabled={props.busy || editing()}
                  onClick={() => { if (current() && !editing()) command(id); }}><bdi>{label}</bdi></button>;
          }}</For>
        </div>
      </Show>
    </article>;
  }}</Show>;
}
