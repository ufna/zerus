import { Show, createEffect, createMemo, onCleanup, untrack, useContext } from "solid-js";
import { inspectorClosed, openInspector, toggleInspectorCard } from "../../store/inspector";
import { menu, setDetailTab, setMenu, type MenuEntry } from "../../store/ui";
import { tr } from "../../i18n";
import { Icon } from "../lib/icons";
import { WidgetContext } from "./widgetSession";

export function WidgetCommands() {
  const session = useContext(WidgetContext)!;
  const entries = createMemo(() => session.items().flatMap(item => {
    const command = item.command();
    return command ? [{
      label: tr("Show %1", command.next), note: item.title + " (" + item.id + ")",
      action() {
        if (!command.action()) return;
        const tab = item.placements.includes("tab");
        session.requestReveal({ item, tab });
        if (tab) setDetailTab("widgets");
        else {
          if (inspectorClosed().has("plan-widgets")) toggleInspectorCard("plan-widgets");
          openInspector("plan");
        }
      },
    }] : [];
  }));

  // Keep the keyboard position during a stream update. Close on a new
  // selection or package revision rather than redirecting an open item.
  let opening: { owners: ReturnType<typeof session.items>; items: MenuEntry[]; update: ReturnType<typeof setMenu> } | undefined;
  const ours = () => opening && untrack(menu)?.items === opening.items ? opening : undefined;
  createEffect(() => {
    const next = entries();
    const current = ours();
    if (!current) return;
    if (session.items() !== current.owners || next.length !== current.items.length) setMenu(undefined);
    else {
      current.items = next;
      current.update?.(next);
    }
  });
  onCleanup(() => { if (ours()) setMenu(undefined); });
  return <Show when={entries().length}>
    <button type="button" class="icon-btn small" aria-label={tr("Widget commands")} data-tip={tr("Widget commands")}
      onClick={e => {
        const rect = e.currentTarget.getBoundingClientRect();
        const items = entries();
        opening = { owners: session.items(), items, update: setMenu({ x: rect.right - 220, y: rect.bottom, items }) };
      }}>
      <Icon name="layers" size={15} />
    </button>
  </Show>;
}
