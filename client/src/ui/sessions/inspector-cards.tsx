import { For, Show, createEffect, createMemo, createSignal, onCleanup, type Component } from "solid-js";
import { planCards } from "../../extensions/layouts";
import { extensionEnabled, type ExtensionFor } from "../../extensions/registry";
import { tr } from "../../i18n";
import { zonedTimeOf } from "../lib/dates";
import { Icon } from "../lib/icons";
import type { ClaudeLoop } from "./claude-loops";
import type { sessionGoal, sessionPlan } from "./inspector-data";
import { InspectorCard } from "./InspectorCard";
import { SessionUsageBreakdown } from "./SessionUsageBreakdown";
import { ChatGPTTasks } from "./ChatGPTTasks";

// A card gets a reactive projection of the selected session. The inspector
// retains the Activity subscription, wait notices and Terminal navigation.
function card<Props extends object>(id: ExtensionFor<"session.inspector">, Render: Component<Props>): Component<Props> {
  return props => <Show when={extensionEnabled(id)}><Render {...props} /></Show>;
}

export const inspectorCards = {
  loops: card(planCards.loops.owner, ClaudeLoops),
  automations: card(planCards.loops.owner, ChatGPTTasks),
  goal: card(planCards.goal.owner, Goal),
  plan: card(planCards.plan.owner, Plan),
  usage: card("session.usage-breakdown", SessionUsageBreakdown),
};

function Goal(props: { read(): ReturnType<typeof sessionGoal> }) {
  const goal = createMemo(props.read);
  return <Show when={goal().objective}>
    <InspectorCard id="plan-goal" title={tr("Goal")} aside={
      <span class="muted">{goal().status === "active" ? tr("Pursuing goal") : goal().status}</span>
    }>
      <p class="icard-text">{goal().objective}</p>
      <Show when={goal().completion}>{completion =>
        <div class="hint">{tr("Reported by the agent. Completion: %1", completion())}</div>
      }</Show>
    </InspectorCard>
  </Show>;
}

function Plan(props: { read(): ReturnType<typeof sessionPlan> }) {
  const items = createMemo(props.read);
  const completed = () => items().filter(item => item.status === "completed").length;
  return <Show when={items().length}>
    <InspectorCard id="plan-tasks" title={tr("Tasks")} aside={
      <span class="dim">{tr("%1 of %2 completed (last recorded)", completed(), items().length)}</span>
    }>
      <For each={items()}>{item =>
        <div class="irow">
          <span class="irow-ico"><Icon name={item.status === "completed" ? "check" : "circle-dot"} size={16} /></span>
          <span class="irow-val ell">{item.title}</span>
          <span class="irow-label">{item.status === "completed" ? tr("Done") : item.status === "in_progress" ? tr("In progress") : tr("To do")}</span>
        </div>
      }</For>
    </InspectorCard>
  </Show>;
}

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
