// Graph geometry, hover chains and card-port linking ported from WhiteWh's
// PlanView. Upstream actions use set_deps and the view's revision; pages stay
// bounded and off-page dependency facts are never erased by an edit.
import { For, Show, createEffect, createMemo, createSignal, createUniqueId, on, onCleanup, onMount } from "solid-js";
import { tr } from "../../i18n";
import type { TeamCard, TeamDependency, TeamView } from "../../store/teams";
import { teamPlanPreferences, sectionCollapsed, type TeamPlanPreferences } from "../../store/teamPlan";
import { PlanToolbar } from "./PlanToolbar";
import { fitPlanZoom, planMatches, planOrigins, planProblem, planTone } from "./planFilters";
import { chain, phasePlans } from "./plan";
import { orthoPath, routeEdges } from "./planLayout";
import { workerOf, currentStage } from "./pipeline-view";
import { canSetDeps, dependencyEditCause, taskState } from "./planTasks";
import "../styles/team-plan.css";

export function PlanView(props: {
  view: TeamView;
  busy: boolean;
  selected: number | null;
  onSelect: (node: number) => void;
  onSetDeps: (node: number, deps: TeamDependency[]) => void;
  preferences?: TeamPlanPreferences;
}) {
  const preferences = props.preferences ?? teamPlanPreferences;
  const state = () => preferences.get(props.view.bar.id);
  const tasks = createMemo(() => props.view.groups.flatMap((group) => group.cards));
  const visible = createMemo(() => tasks().filter((task) => planMatches(task, state())));
  const plans = createMemo(() => phasePlans(visible()));
  const collapsed = (phase: number) => sectionCollapsed(state(), phase);
  let host!: HTMLDivElement;
  // Fit short graphs by default. Keep long plans readable and leave the
  // explicit zoom untouched across refreshes and viewport changes.
  const [width, setWidth] = createSignal(0);
  onMount(() => {
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setWidth(host.clientWidth));
    observer.observe(host);
    onCleanup(() => observer.disconnect());
  });
  const zoom = createMemo(() => state().zoomSet ? state().zoom :
    Math.max(0.8, fitPlanZoom(width() - 6, plans().map(p => p.layout.width)) ?? 1));
  const fit = () => {
    const widths = plans().filter((plan) => !collapsed(plan.phase)).map((plan) => plan.layout.width);
    const zoom = fitPlanZoom(host.clientWidth - 24, widths);
    if (zoom !== undefined) preferences.update(props.view.bar.id, { zoom });
  };
  const [hover, setHover] = createSignal<number | null>(null);
  const [link, setLink] = createSignal<number | null>(null);
  const [edge, setEdge] = createSignal<{ from: number; to: number } | null>(null);
  const focusNode = () => hover() ?? props.selected;
  const lit = createMemo(() => {
    const node = focusNode();
    return node !== null && visible().some((task) => task.node === node) ? chain(tasks(), node) : null;
  });
  const marker = createUniqueId();
  let cancelDrag: (() => void) | undefined;
  const reset = () => { cancelDrag?.(); setLink(null); setEdge(null); };
  createEffect(on(() => `${props.view.bar.id}/${props.view.revision}`, reset, { defer: true }));
  createEffect(on(state, reset, { defer: true }));
  onCleanup(() => cancelDrag?.());
  const editable = (task: TeamCard) => canSetDeps(task, props.view.bar.status, props.busy);
  const connect = (from: number, to: number) => {
    const target = tasks().find((task) => task.node === to);
    if (!target || !tasks().some((task) => task.node === from) || !editable(target) || from === to || target.deps?.some((dep) => dep.node === from)) return;
    props.onSetDeps(to, [...(target.deps ?? []), { node: from }]);
    setLink(null);
  };
  const startLink = (event: PointerEvent, from: number) => {
    if (event.button !== 0 || props.busy) return;
    event.preventDefault(); event.stopPropagation();
    cancelDrag?.(); setLink(from); setEdge(null);
    const revision = props.view.revision;
    const done = (up: PointerEvent) => {
      cleanup();
      const target = document.elementFromPoint(up.clientX, up.clientY)?.closest("[data-plan-task]");
      const to = Number(target?.getAttribute("data-plan-task"));
      if (revision === props.view.revision && to) connect(from, to);
    };
    const cancel = () => { cleanup(); setLink(null); };
    const cleanup = () => {
      window.removeEventListener("pointerup", done); window.removeEventListener("pointercancel", cancel); window.removeEventListener("blur", cancel);
      cancelDrag = undefined;
    };
    window.addEventListener("pointerup", done, { once: true }); window.addEventListener("pointercancel", cancel, { once: true }); window.addEventListener("blur", cancel, { once: true });
    cancelDrag = cleanup;
  };
  const edgeCause = () => {
    const target = tasks().find((task) => task.node === edge()?.to);
    return target ? dependencyEditCause(target, props.view.bar.status) : "";
  };
  const remove = () => {
    const chosen = edge();
    const target = tasks().find((task) => task.node === chosen?.to);
    if (!chosen || !target || !editable(target)) return;
    props.onSetDeps(target.node, (target.deps ?? []).filter((dep) => dep.node !== chosen.from));
    setEdge(null);
  };
  return <div ref={host} class="team-plan" data-team-graph tabIndex={0} aria-label={tr("Task dependency graph")}
    onKeyDown={(event) => {
      if (event.target instanceof HTMLElement && event.target.closest("input,textarea,[contenteditable=true]")) return;
      if (event.key === "Escape") { reset(); return; }
      if (event.key === "Delete" && edge()) { event.preventDefault(); remove(); }
    }}>
    <PlanToolbar state={{ ...state(), zoom: zoom() }} onChange={(patch) => preferences.update(props.view.bar.id, patch)} onFit={fit} showOrigins={visible().some((task) => task.origin != null)}
      sections={plans().length ? { allCollapsed: plans().every((plan) => collapsed(plan.phase)), onFold: (allCollapsed) => preferences.update(props.view.bar.id, { allCollapsed, sections: [] }) } : undefined} />
    <Show when={state().filter === "problems"}><p role="note">{tr("Problems shows held tasks and tasks with an unsuccessful stop outcome on this page.")}</p></Show>

    <Show when={edgeCause()}>{(cause) => <p role="note" data-dependency-edit-cause>{cause()}</p>}</Show>
    <Show when={link() !== null}><p role="status">{tr("Choose the task that depends on #%1.", link()!)} <button type="button" class="btn small" onClick={reset}>{tr("Cancel")}</button></p></Show>
    <Show when={props.view.after || props.view.next || props.view.truncated}><p role="note">{tr("This graph shows the current queue page. Dependencies outside this page are listed on the cards.")}</p></Show>
    <Show when={!visible().length}><p role="status">{tr("No tasks on this page match these filters.")}</p></Show>
    <For each={plans().map(p => p.phase)}>{(phase, index) => {
      const plan = () => plans()[index()];
      const cards = createMemo(() => new Map(plan().cards.map(t => [t.node, t])));
      return <section class="team-plan-phase">
      <h3><button type="button" class="team-plan-section-toggle" data-plan-section={phase} aria-expanded={!collapsed(phase)} onClick={() => preferences.toggleSection(props.view.bar.id, phase)}>
        <span aria-hidden="true">{collapsed(phase) ? "▸" : "▾"}</span><span>{phase === 0 ? tr("Queue") : tr("Phase %1", phase)}</span><Show when={props.view.plan?.list?.rows.find((row) => row.n === phase)?.title}>{(title) => <span class="ell">{title()}</span>}</Show>
        <span class="team-phase-meter" aria-hidden="true"><i style={{ width: (100 * plan().cards.filter((t) => t.state === "accepted").length / plan().cards.length) + "%" }} /></span>
        <span class="count" title={tr("Accepted on this page")}>{plan().cards.filter((t) => t.state === "accepted").length}/{plan().cards.length}</span>
      </button></h3>
      <Show when={!collapsed(phase)}>
      <div class="team-plan-scroll"><div class="team-plan-scale-space" style={{ width: `${plan().layout.width * zoom()}px`, height: `${plan().layout.height * zoom()}px` }}><div class="team-plan-canvas team-plan-scaled" style={{ width: `${plan().layout.width}px`, height: `${plan().layout.height}px`, transform: `scale(${zoom()})` }}>
        <For each={plan().layout.labels}>{(label) => <span class="team-plan-layer" style={{ left: `${label.x}px`, width: `${label.w}px` }}>{tr("Layer %1", label.layer + 1)}<span>{label.count}</span></span>}</For>
        <svg class="team-plan-edges" width={plan().layout.width} height={plan().layout.height}>
          <defs><marker id={`${marker}-${phase}`} viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto"><path d="M 0 0 L 8 4 L 0 8 z" /></marker></defs>
          <For each={routeEdges(plan().layout, planOrigins(plan().cards))}>{(route) => <path d={orthoPath(route.points)} marker-end={`url(#${marker}-${phase})`} class="team-plan-edge team-plan-origin" data-plan-origin={`${route.from}/${route.to}`} />}</For>
          <For each={plan().routes}>{(route) => {
            const target = () => tasks().find((task) => task.node === route.to)!;
            const selected = () => edge()?.from === route.from && edge()?.to === route.to;
            const soft = () => target()?.deps?.find((dep) => dep.node === route.from)?.kind === "soft";
            return <>
              <path d={orthoPath(route.points)} marker-end={`url(#${marker}-${phase})`} class="team-plan-edge" classList={{ selected: selected(), soft: soft(), trail: !!lit()?.has(route.from) && !!lit()?.has(route.to), faded: !!lit() && (!lit()?.has(route.from) || !lit()?.has(route.to)) }} />
              <path d={orthoPath(route.points)} class="team-plan-edge-hit" classList={{ soft: soft() }}
              data-edge={`${route.from}/${route.to}`} tabIndex={0} role="button" aria-pressed={selected()} aria-label={tr("Dependency #%1 to #%2", route.from, route.to)}
              onClick={(event) => { event.stopPropagation(); setLink(null); setEdge({ from: route.from, to: route.to }); event.currentTarget.focus(); }}
              onKeyDown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); setEdge({ from: route.from, to: route.to }); } }} />
            </>;
          }}</For>
        </svg>
        <For each={[...cards().keys()]}>{node => {
          const task = () => cards().get(node)!;
          const rect = () => plan().layout.rects.get(node)!;
          const person = () => currentStage(task())?.holder || currentStage(task())?.assignee || workerOf(task()) || task().role;
          const external = () => (task().deps ?? []).filter((dep) => !plan().layout.rects.has(dep.node));
          return <div class="team-plan-node" data-plan-task={node} data-state={task().state} data-plan-tone={planTone(task())} data-plan-problem={planProblem(task())} classList={{ selected: props.selected === node, dim: !!lit() && !lit()!.has(node) }}
            style={{ left: `${rect().x}px`, top: `${rect().y}px`, width: `${rect().w}px`, height: `${rect().h}px` }} onPointerEnter={() => setHover(node)} onPointerLeave={() => setHover(null)}>
            <button type="button" class="team-plan-port input" title={dependencyEditCause(task(), props.view.bar.status)} disabled={!editable(task()) || link() === null || link() === node} aria-label={tr("Add dependency to #%1", node)}
              onClick={() => { if (link() !== null) connect(link()!, node); }}>←</button>
            <button type="button" class="team-plan-card" aria-pressed={props.selected === node} onClick={() => { setEdge(null); props.onSelect(node); }}
              title={[task().title, person(), taskState(task()), ...(task().deps ?? []).map((dep) => `#${dep.node}${dep.kind === "soft" ? ` (${tr("soft")})` : ""}`), ...(task().origin != null ? [tr("Spawned from #%1", task().origin!)] : [])].join(", ")}>
              <b><small>#{node}</small> {task().title}</b>
              <span class="team-node-meta"><Show when={person()}><span class="team-node-worker">{person()}</span></Show>
                <span class="team-node-status">{taskState(task())}</span><Show when={external().length}><span class="team-node-external">↤{external().map((dep) => `#${dep.node}`).join(", ")}</span></Show><Show when={task().origin != null}> — {tr("Spawned from #%1", task().origin!)}</Show></span>
            </button>
            <button type="button" class="team-plan-port output" disabled={props.busy || !["running", "paused"].includes(props.view.bar.status)} aria-label={tr("Use #%1 as a dependency", node)}
              onPointerDown={(event) => startLink(event, node)} onClick={() => { setEdge(null); setLink(node); }}>→</button>
          </div>;
        }}</For>
      </div></div></div>
      </Show>
    </section>;
    }}</For>
  </div>;
}
