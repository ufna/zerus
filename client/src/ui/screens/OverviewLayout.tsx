import { createSignal, For, onCleanup, Show } from "solid-js";
import type { overviewLayout, OverviewPart } from "../../extensions/overviewLayout";
import { tr } from "../../i18n";
import { toast } from "../../store/notices";
import { Icon } from "../lib/icons";
import { OverviewDialog } from "./OverviewDialog";
import { Switch } from "./settings/ui";

const label = (id: OverviewPart) => ({
  machines: tr("Machines"), limits: tr("Account limits"), metrics: tr("Extension metrics"), sessions: tr("Sessions"),
})[id];

export function OverviewLayout(props: { layout: ReturnType<typeof overviewLayout>; close(): void }) {
  const layout = props.layout;
  const [errors, setErrors] = createSignal(new Set<string>());
  const pending = new Map<string, Promise<boolean>>();
  let closed = false;
  onCleanup(() => { closed = true; });
  async function apply(save: Promise<boolean>, key = "layout") {
    pending.set(key, save);
    const ok = await save;
    if (pending.get(key) !== save) return;
    pending.delete(key);
    if (closed && !ok) toast(tr("Customize Overview"), tr("Could not save this change."), "warn");
    setErrors(previous => {
      const next = new Set(previous);
      if (ok) next.delete(key);
      else next.add(key);
      return next;
    });
  }
  function move(id: OverviewPart, by: -1 | 1, button: HTMLButtonElement) {
    const row = button.closest("li");
    void apply(layout.move(id, by));
    // Reordering a focused node can reset focus to the document body.
    queueMicrotask(() => {
      if (!row?.isConnected) return;
      const next = button.disabled ? row.querySelector<HTMLButtonElement>(".icon-btn:enabled") : button;
      next?.focus();
    });
  }
  return <OverviewDialog title={tr("Customize Overview")} close={props.close} icon={<Icon name="layout-dashboard" size={18} />}>
    <div class="ov-editor">
      <p>{tr("Changes are saved on this computer. Adjacent compact blocks share a row when space allows.")}</p>
      <ol>
        <For each={layout.items()}>{(id, i) =>
          <li data-part={id}>
            <Switch label={label(id)} checked={layout.visible(id)} onChange={on => void apply(layout.show(id, on), id === "machines" || id === "limits" ? id : "layout")} />
            <strong>{label(id)}</strong>
            <button class="btn ov-size" aria-label={tr("Full width for %1", label(id))}
              aria-pressed={layout.wide(id)} onClick={() => void apply(layout.resize(id))}>
              <Icon name={layout.wide(id) ? "square" : "panel-right"} size={14} />
              {layout.wide(id) ? tr("Full width") : tr("Compact")}
            </button>
            <button class="icon-btn" aria-label={tr("Move %1 up", label(id))} disabled={i() === 0}
              onClick={e => move(id, -1, e.currentTarget)}><Icon name="arrow-up" size={15} /></button>
            <button class="icon-btn" aria-label={tr("Move %1 down", label(id))} disabled={i() === layout.items().length - 1}
              onClick={e => move(id, 1, e.currentTarget)}><Icon name="arrow-down" size={15} /></button>
          </li>
        }</For>
      </ol>
      <p>{tr("Machine cards and account limits use the switches in Extensions. Resetting the layout keeps these switches unchanged.")}</p>
      <Show when={errors().size > 0}><p role="alert">{tr("Could not save this change.")}</p></Show>
      <footer>
        <button class="btn" onClick={() => void apply(layout.reset())}><Icon name="rotate-ccw" size={14} />{tr("Reset layout")}</button>
        <button class="btn primary" onClick={props.close}>{tr("Close")}</button>
      </footer>
    </div>
  </OverviewDialog>;
}
