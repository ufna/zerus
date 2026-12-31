import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import {
  defaultLaunchers, defaultPlan, launcherOrder, planOrder, saveLauncherOrder,
  isPackagePart, planCards, type LayoutKind, type PlanPart,
} from "../../../extensions/layouts";
import { extensionConfigured } from "../../../extensions/registry";
import { inspectorEditor } from "../../../extensions/inspectorPackages";
import { providerAdapters } from "../../../extensions/providerAdapters";
import { launcherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { tr } from "../../../i18n";
import { toast } from "../../../store/notices";
import { settingsAvailable } from "../../../store/settings";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";

const launcher = (id: LauncherId) => providerAdapters.find(entry => entry.launcher === id)!;

function OrderList<T extends string>(props: {
  ids: readonly T[];
  title: string;
  label(id: T): string;
  icon(id: T): JSX.Element;
  visible(id: T): boolean;
  badge?(id: T): string | undefined;
  custom: boolean;
  save(ids?: readonly T[]): Promise<boolean>;
}) {
  const [saving, setSaving] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const [target, setTarget] = createSignal<T>();
  const locked = () => saving() || !settingsAvailable();
  let active = true;
  let dragging: { id: T; row: HTMLElement } | undefined;
  onCleanup(() => { active = false; });
  async function save(ids?: readonly T[]) {
    if (!active || locked()) return;
    setSaving(true);
    setFailed(false);
    try {
      if (!await props.save(ids)) {
        if (active) setFailed(true);
        else toast(tr("Customize order"), tr("Could not save this change."), "warn");
      }
    } finally { setSaving(false); }
  }
  function move(id: T, to: number, row: HTMLElement) {
    const ids = [...props.ids];
    const from = ids.indexOf(id);
    if (locked() || from < 0 || from === to || to < 0 || to >= ids.length) return;
    ids.splice(from, 1);
    ids.splice(to, 0, id);
    void save(ids);
    // Reordering a keyed DOM node can drop focus, especially at a boundary.
    queueMicrotask(() => { if (row.isConnected) row.focus(); });
  }
  const done = () => { dragging = undefined; setTarget(undefined); };
  return <>
    <div class="extension-order-caption">
      <span>{props.title}</span>
      <button type="button" class="btn small" disabled={locked() || !props.custom} onClick={() => void save()}>
        <Icon name="rotate-ccw" size={13} />{tr("Reset order")}
      </button>
    </div>
    <Show when={failed()}><p class="set-foot" role="alert">{tr("Could not save this change.")}</p></Show>
    <ol aria-label={props.title} aria-busy={saving()}>
      <For each={props.ids}>{(id, index) => {
        let row!: HTMLLIElement;
        const arrow = (by: -1 | 1) => {
          const label = () => by < 0 ? tr("Move %1 up", props.label(id)) : tr("Move %1 down", props.label(id));
          return <button type="button" class="icon-btn" title={label()} aria-label={label()}
            disabled={locked() || index() + by < 0 || index() + by >= props.ids.length}
            onClick={() => move(id, index() + by, row)}>
            <Icon name={by < 0 ? "arrow-up" : "arrow-down"} size={15} />
          </button>;
        };
        return <li ref={row} data-part={id} tabindex={settingsAvailable() ? 0 : -1}
          data-shortcut-claims="Alt+Up Alt+Down" aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          classList={{ "order-target": target() === id }} draggable={!locked()}
          onKeyDown={e => {
            if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !["ArrowUp", "ArrowDown"].includes(e.key)) return;
            e.preventDefault();
            e.stopPropagation();
            move(id, index() + (e.key === "ArrowUp" ? -1 : 1), row);
          }}
          onDragStart={e => {
            if (locked()) return e.preventDefault();
            dragging = { id, row };
            e.dataTransfer?.setData("application/x-zerus-extension-order", id);
          }}
          onDragEnd={done}
          onDragOver={e => {
            if (!dragging || locked()) return;
            e.preventDefault();
            setTarget(() => dragging?.id === id ? undefined : id);
          }}
          onDrop={e => {
            if (!dragging) return;
            e.preventDefault();
            const source = dragging;
            done();
            move(source.id, index(), source.row);
          }}>
          <span class="order-grip" title={tr("Drag or use Alt+Up and Alt+Down to reorder")}><Icon name="grip-vertical" size={14} /></span>
          <span class="order-number">{index() + 1}</span>
          {props.icon(id)}
          <strong>{props.label(id)}</strong>
          <Show when={props.badge?.(id)}>{label => <span class="chip">{label()}</span>}</Show>
          <Show when={!props.visible(id)}><span class="chip">{tr("Hidden")}</span></Show>
          {arrow(-1)}{arrow(1)}
        </li>;
      }}</For>
    </ol>
  </>;
}

export function ExtensionOrder(props: { kind: LayoutKind; select(kind: LayoutKind): void }) {
  const editor = inspectorEditor();
  const agents = () => props.kind === "launchers";
  return <section class="set-group extension-order" data-setting={agents() ? "launcher-order" : "plan-order"}>
    <div class="extension-filters" role="group" aria-label={tr("Customize order")}>
      <button type="button" aria-pressed={agents()} onClick={() => props.select("launchers")}>{tr("New session")}</button>
      <button type="button" aria-pressed={!agents()} onClick={() => props.select("plan")}>{tr("Plan & agents")}</button>
    </div>
    <p class="set-group-hint">{agents()
      ? launcherOrder()
        ? tr("New dialogs group accounts by agent in this order. Account priorities stay unchanged.")
        : tr("Each computer supplies its own order. Move an agent to group accounts in the order below.")
      : tr("The message queue follows Main agent. Moving a hidden card keeps it hidden.")}</p>
    <Show when={agents()} fallback={
      <OrderList<PlanPart> ids={editor.items()} custom={planOrder() !== defaultPlan} save={editor.save}
        title={tr("Card order in Plan & agents")} label={id => planCards[id].label()}
        visible={id => {
          if (isPackagePart(id)) return true;
          const owner = planCards[id].owner;
          return owner === null || extensionConfigured(owner);
        }} badge={id => isPackagePart(id) ? tr("Local package") : undefined}
        icon={id => <Icon name={planCards[id].icon} size={17} />} />
    }>
      <OrderList<LauncherId> ids={launcherOrder() ?? defaultLaunchers} custom={!!launcherOrder()} save={saveLauncherOrder}
        title={tr("Agent order in New session")} label={id => launcher(id).label} visible={launcherVisible}
        icon={id => <Show when={launcher(id).kind} fallback={<Icon name="plug" size={17} />}>
          {kind => <AgentTile agent={kind()} size={22} />}
        </Show>} />
    </Show>
  </section>;
}
