import { For, Show, createEffect, createMemo, createSignal, onCleanup, type Component } from "solid-js";
import { extensionEnabled, type ExtensionFor } from "../../extensions/registry";
import { tr } from "../../i18n";
import { zonedTimeOf } from "../lib/dates";
import { Icon } from "../lib/icons";
import type { ClaudeLoop } from "./claude-loops";
import { InspectorCard } from "./InspectorCard";
import { SessionUsageBreakdown } from "./SessionUsageBreakdown";

// A card gets a reactive projection of the selected session. The inspector
// retains the Activity subscription, wait notices and Terminal navigation.
function card<Props extends object>(id: ExtensionFor<"session.inspector">, Render: Component<Props>): Component<Props> {
  return props => <Show when={extensionEnabled(id)}><Render {...props} /></Show>;
}

export const inspectorCards = {
  loops: card("session.claude-loops", ClaudeLoops),
  usage: card("session.usage-breakdown", SessionUsageBreakdown),
};

function ClaudeLoops(props: { jobs(at: number): ClaudeLoop[]; available: boolean; handoff(id: string): void }) {
  const [tick, advance] = createSignal(0);
  let live = true;
  onCleanup(() => { live = false; });
  const loops = createMemo(() => {
    tick();
    return props.jobs(Date.now() / 1000);
  }, undefined, {
    equals: (a, b) => a.length === b.length && a.every((job, i) =>
      job.id === b[i].id && job.scope === b[i].scope && job.nextAt === b[i].nextAt && job.mode === b[i].mode),
  });
  // The host sorts by next run, with unknown dates last. Labels show
  // absolute times, so only wake at expiry, or once a minute to account
  // for clock changes. No timer for an empty or undated schedule.
  createEffect(() => {
    tick();
    const next = loops()[0]?.nextAt;
    if (next == null) return;
    const delay = Math.max(1, Math.min(60_000, Math.ceil(next * 1000 - Date.now())));
    const timer = setTimeout(() => advance(n => n + 1), delay);
    onCleanup(() => clearTimeout(timer));
  });
  const handoff = (shown: ClaudeLoop) => {
    if (!live || !props.available || !props.jobs(Date.now() / 1000).some(current =>
      current.scope === shown.scope && current.id === shown.id && current.mode === shown.mode && current.nextAt === shown.nextAt)) return;
    props.handoff(shown.id);
  };
  return <Show when={loops().length}>
    <InspectorCard id="plan-claude-loops" title={tr("Claude loops")}>
      <For each={loops()}>{(job) => <>
        <div class="irow">
          <span class="irow-ico"><Icon name="clock" size={16} /></span>
          <span class="irow-val ell"><code>{job.id}</code></span>
          <span class="irow-label">{job.mode === "fixed" ? tr("Fixed interval") : tr("Dynamic wakeup")}</span>
        </div>
        <div class="irow">
          <span class="irow-val">{job.nextAt === null ? tr("Next run unavailable") : tr("Next run %1", zonedTimeOf(new Date(job.nextAt * 1000)))}</span>
          <button type="button" class="btn small" disabled={!props.available}
            title={!props.available ? tr("Terminal is unavailable for this session.") : undefined}
            aria-label={tr("Stop loop %1 in Terminal", job.id)} onClick={() => handoff(job)}>{tr("Stop in Terminal")}</button>
        </div>
      </>}</For>
    </InspectorCard>
  </Show>;
}
