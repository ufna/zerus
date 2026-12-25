import { createMemo, Show } from "solid-js";
import { planCards } from "../../extensions/layouts";
import { tr } from "../../i18n";
import { InspectorCard } from "./InspectorCard";
import "../styles/inspector-packages.css";

type Progress = { done: number; working: number; pending: number; total: number; partial: boolean };
type Subagents = { working: number; attention: number; total: number };
export type CardInput<T> = { sources: readonly string[]; read(): T | undefined };

// Source changes update attribution. Only the first grant and final revoke
// should change which session projections are being observed.
export function counters<T>(props: CardInput<T>) {
  const active = createMemo(() => props.sources.length > 0);
  return createMemo(() => active() ? props.read() : undefined);
}

export function Sources(props: { ids: readonly string[] }) {
  return <bdi class="ipkg-sources" title={props.ids.join(", ")}>
    <span class="sr-only">{tr("Source")} </span>
    <span class="ell">{props.ids[0]}</span>
    <Show when={props.ids.length > 1}>
      <span aria-hidden="true">+{props.ids.length - 1}</span>
      <span class="sr-only">, {props.ids.slice(1).join(", ")}</span>
    </Show>
  </bdi>;
}

export function PackageProgress(props: CardInput<Progress>) {
  const counts = counters(props);
  const title = planCards["package-progress"].label;
  return <Show when={counts()}>{value => {
    const unknown = () => value().total - value().done - value().working - value().pending;
    return <InspectorCard id="plan-package-progress" title={title()} aside={<Sources ids={props.sources} />}>
      <div class="ipkg-summary">
        <span>{tr("%1 of %2 completed", value().done, value().total)}</span>
        <Show when={value().partial}><span class="warn">{tr("Partial data")}</span></Show>
      </div>
      <progress class="ipkg-progress" aria-label={title()} value={value().done} max={value().total} />
      <dl class="ipkg-counts tabular">
        <div><dt>{tr("Done")}</dt><dd>{value().done}</dd></div>
        <div><dt>{tr("In progress")}</dt><dd>{value().working}</dd></div>
        <div><dt>{tr("To do")}</dt><dd>{value().pending}</dd></div>
        <Show when={unknown() > 0}><div><dt>{tr("Unknown")}</dt><dd>{unknown()}</dd></div></Show>
      </dl>
    </InspectorCard>;
  }}</Show>;
}

export function PackageSubagents(props: CardInput<Subagents>) {
  const counts = counters(props);
  return <Show when={counts()}>{value =>
    <InspectorCard id="plan-package-subagents" title={planCards["package-subagents"].label()} aside={<Sources ids={props.sources} />}>
      <dl class="ipkg-counts tabular">
        <div><dt>{tr("Working")}</dt><dd>{value().working}</dd></div>
        <div><dt>{tr("Needs attention")}</dt><dd>{value().attention}</dd></div>
        <div><dt>{tr("Total")}</dt><dd>{value().total}</dd></div>
      </dl>
    </InspectorCard>
  }</Show>;
}
