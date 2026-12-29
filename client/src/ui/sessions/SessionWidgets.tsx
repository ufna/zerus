import { For, Show, createEffect, useContext } from "solid-js";
import { widgetValue } from "../../extensions/widgets";
import { ACTIVITY_WINDOW_LIMIT } from "../../extensions/activityBreakdown";
import { tr } from "../../i18n";
import { Icon } from "../lib/icons";
import { InspectorCard } from "./InspectorCard";
import { WidgetContext } from "./widgetSession";
import "../styles/session-widgets.css";

function Widgets(props: { compact?: boolean }) {
  const session = useContext(WidgetContext)!;
  const sample = session.window.histogram;
  const placement = () => props.compact ? "inspector" : "tab";
  return <>
    <p class="widget-window">{!sample() ? tr("Waiting for current Activity data") :
      tr("Based on up to %1 recent entries in the loaded Activity window.", ACTIVITY_WINDOW_LIMIT)}</p>
    <div class="session-widgets">
      <For each={session.items().filter(item => item.placements.includes(placement()))}>{item =>
        <article class="session-widget" ref={element => createEffect(() => {
          const target = session.reveal();
          if (target?.item !== item || target.tab === !!props.compact) return;
          element.scrollIntoView({ block: "nearest" });
          session.requestReveal(undefined);
        })}>
          <header><strong><bdi>{item.title}</bdi></strong><small>{item.id}</small></header>
          <div class="widget-view"><bdi>{item.view().name}</bdi></div>
          <dl>
            <For each={props.compact ? item.view().rows.slice(0, 1) : item.view().rows}>{row =>
              <div><dt><bdi>{row.label}</bdi></dt><dd>{widgetValue(row, sample()) ?? (sample() ? tr("No data") : "—")}</dd></div>
            }</For>
          </dl>
          <Show when={item.command()}>{command =>
            <button type="button" class="btn small" onClick={() => command().action()}>
              <Icon name="arrow-right" size={13} /><bdi>{tr("Show %1", command().next)}</bdi>
            </button>
          }</Show>
        </article>
      }</For>
    </div>
  </>;
}

export function WidgetInspector() {
  const session = useContext(WidgetContext);
  return <Show when={session?.items().some(item => item.placements.includes("inspector"))}>
    <InspectorCard id="plan-widgets" title={tr("Widgets")}><Widgets compact /></InspectorCard>
  </Show>;
}

export function WidgetTab() {
  return <section class="widget-tab" aria-label={tr("Session widgets")}>
    <h2>{tr("Session widgets")}</h2>
    <Widgets />
  </section>;
}
