import { For, Show, createMemo, createSignal, createUniqueId, onCleanup, onMount } from "solid-js";
import type { Translate } from "./ProviderView";
import { validInput, type GraphEdit, type GraphNode, type View } from "./view";

type Props = {
  nodes: GraphNode[];
  edit: GraphEdit;
  action?: View["actions"][number];
  tr: Translate;
  initialNode?: string;
  onInspect?: (id: string) => void;
  busy?: boolean;
  editing: boolean;
  setEditing: (value: boolean) => void;
  confirm: (value: string) => void;
};

// A dedicated gutter keeps even long edges out of the labels. Every
// prerequisite is above its destination in the validated provider order.
function arrow(from: number, to: number) {
  const x = 34 - 4 * Math.log2(to - from);
  return `M40 ${40 * from + 20} H${x} q-6 0 -6 6 V${40 * to + 14} q0 6 6 6 H39 l-5 -4 m5 4 -5 4`;
}

export function ProviderGraph(props: Props) {
  const { nodes, edit, tr } = props;
  const heading = createUniqueId();
  const details = createUniqueId();
  const order = new Map(nodes.map((node, i) => [node.id, i]));
  const choices = new Map(edit.editable.map((key, i) => {
    const allowed = edit.allowed?.[i].choices;
    const earlier = nodes.slice(0, order.get(key)!);
    return [key, allowed ? earlier.filter(item => allowed.includes(item.id)) : earlier] as const;
  }));
  const initial = nodes.find(node => node.id === props.initialNode) ??
    nodes.find(node => choices.get(node.id)?.length) ?? nodes[order.get(edit.editable[0]) ?? 0];
  const [selected, select] = createSignal(initial);
  const [draft, setDraft] = createSignal<string[]>([]);
  const locked = () => props.busy || props.editing;
  const options = createMemo(() => choices.get(selected().id) ?? []);
  const before = createMemo(() => nodes.filter(node => selected().after.includes(node.id)));
  const after = createMemo(() => nodes.filter(node => node.after.includes(selected().id)));
  const incoming = () => props.editing ? draft() : selected().after;
  const number = (node: GraphNode) => order.get(node.id)! + 1;
  const activeEdges = () => [
    ...incoming().map(id => arrow(order.get(id)!, number(selected()) - 1)),
    ...after().map(node => arrow(number(selected()) - 1, number(node) - 1)),
  ].join(" ");
  // Dense graphs show only the selected node's direct edges. The adjacent
  // inspector always lists both directions in full, including offscreen nodes.
  const edges = nodes.flatMap((node, i) => node.after.map(id => arrow(order.get(id)!, i)));
  const buttons: HTMLButtonElement[] = [];
  let scroll!: HTMLDivElement;
  let editButton: HTMLButtonElement | undefined;

  function inspect(node: GraphNode) {
    if (locked()) return;
    select(node);
    props.onInspect?.(node.id);
    buttons[number(node) - 1].focus();
  }
  onMount(() => {
    const button = buttons[number(initial) - 1];
    scroll.scrollTop = Math.max(0, button.offsetTop - (scroll.clientHeight - button.offsetHeight) / 2);
  });

  function Related(group: { title: string; items: GraphNode[] }) {
    return <div class="provider-related">
      <span>{group.title}</span>
      <Show when={group.items.length} fallback={<span>{tr("None")}</span>}>
        <For each={group.items}>{node =>
          <button type="button" disabled={props.busy} onClick={() => inspect(node)}>
            <span>{number(node)}</span> <bdi>{node.label}</bdi>
          </button>
        }</For>
      </Show>
    </div>;
  }

  function Picker() {
    const action = props.action;
    if (!action) return null;
    // Capture only this edit. A queued event after Cancel must never apply
    // the next node's draft, even within the same view and command ticket.
    const node = selected();
    let open = true;
    onCleanup(() => { open = false; });
    const current = () => open && props.editing && !props.busy && node === selected();
    const changed = () => draft().length !== node.after.length || draft().some(id => !node.after.includes(id));
    const atLimit = () => draft().length >= edit.max;
    let field!: HTMLFieldSetElement;
    onMount(() => field.querySelector<HTMLInputElement>("input:enabled")?.focus());
    function cancel() {
      if (!current()) return;
      props.setEditing(false);
      editButton?.focus();
    }
    function confirm() {
      if (!current() || !changed()) return;
      // Only offer checked, allowed IDs in graph order, independent of click order.
      const keys = options().filter(item => draft().includes(item.id)).map(item => item.id);
      const value = [node.id, ...keys].join(" ");
      if (keys.length === draft().length && keys.length <= edit.max && validInput(value)) props.confirm(value);
    }
    return <div class="provider-picker-body" onKeyDown={event => {
      if (event.key === "Escape") { event.stopPropagation(); event.preventDefault(); cancel(); }
    }}>
      <fieldset ref={field}>
        <legend><bdi>{action.input}</bdi></legend>
        <span role="status">{tr("%1 of %2 selected", draft().length, edit.max)}</span>
        <div class="provider-options">
          <For each={options()}>{item => {
            const checked = () => draft().includes(item.id);
            return <label class="check">
              <input type="checkbox" checked={checked()} disabled={props.busy || (!checked() && atLimit())}
                onChange={event => {
                  if (!current() || checked() === event.currentTarget.checked || (!checked() && atLimit())) return;
                  setDraft(checked() ? draft().filter(id => id !== item.id) : [...draft(), item.id]);
                }} />
              <span>{number(item)}</span> <bdi>{item.label}</bdi>
            </label>;
          }}</For>
        </div>
      </fieldset>
      <div class="provider-edit-actions">
        <button type="button" class="btn" disabled={props.busy} onClick={cancel}>{tr("Cancel")}</button>
        <button type="button" class="btn primary" disabled={props.busy || !changed()} onClick={confirm}>
          <bdi>{action.label}</bdi>
        </button>
      </div>
    </div>;
  }

  return <section class="provider-graph" data-editing={props.editing || undefined}>
    <h4 id={heading}>{tr("Dependencies")}</h4>
    <div class="provider-graph-body">
      <div class="provider-map" ref={scroll} role="toolbar" aria-orientation="vertical" aria-labelledby={heading}
        onKeyDown={event => {
          if (locked()) return;
          const i = number(selected()) - 1;
          const index = { ArrowUp: i - 1, ArrowDown: i + 1, Home: 0, End: nodes.length - 1 }[event.key];
          if (index === undefined) return;
          event.preventDefault();
          if (nodes[index]) inspect(nodes[index]);
        }}>
        <div class="provider-map-track">
          <svg aria-hidden="true" viewBox={`0 0 42 ${40 * nodes.length}`} preserveAspectRatio="none">
            <Show when={!props.editing && edges.length <= 24}><path d={edges.join(" ")} /></Show>
            <path class="active" d={activeEdges()} />
          </svg>
          <For each={nodes}>{(node, index) =>
            <button type="button" ref={button => { buttons[index()] = button; }} title={node.label}
              aria-pressed={selected() === node} aria-controls={details} tabIndex={selected() === node ? 0 : -1}
              disabled={locked()} onClick={() => inspect(node)}
              classList={{ related: incoming().includes(node.id) || node.after.includes(selected().id) }}>
              <span>{index() + 1}</span> <bdi>{node.label}</bdi>
            </button>
          }</For>
        </div>
      </div>
      <div class="provider-inspect" id={details}>
        <strong aria-live="polite"><span>{number(selected())}</span> <bdi>{selected().label}</bdi></strong>
        <Show when={props.editing} fallback={<>
          <Related title={tr("Depends on")} items={before()} />
          <Related title={tr("Required by")} items={after()} />
          <Show when={options().length} fallback={<span>{tr("Read only")}</span>}>
            <button type="button" class="btn" ref={editButton} disabled={props.busy}
              onClick={() => {
                if (locked() || !options().length) return;
                setDraft([...selected().after]);
                props.setEditing(true);
              }}>{tr("Change dependencies")}</button>
          </Show>
        </>}>
          <Picker />
        </Show>
      </div>
    </div>
  </section>;
}
