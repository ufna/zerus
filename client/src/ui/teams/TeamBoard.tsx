import { For, Show, createMemo, createSignal, on, createEffect } from "solid-js";
import { tr } from "../../i18n";
import { teamPlanPreferences } from "../../store/teamPlan";
import type { TeamCard, TeamView } from "../../store/teams";
import { TextInput } from "../lib/TextField";
import { Icon } from "../lib/icons";
import { boardColumns, type BoardColumn } from "./pipeline-view";
import { planProblem } from "./planFilters";
import { TeamTaskCard } from "./TeamTaskCard";

function columnLabel(column: BoardColumn): string {
  switch (column.key) {
    case "queue": return tr("Queue");
    case "work": return tr("In work");
    case "submitted": return tr("Submitted");
    case "review": return tr("In review");
    case "test": return tr("In test");
    case "land":
    case "land_v1": return tr("Landing");
    case "accepted": return tr("Accepted");
    case "cancelled": return tr("Cancelled");
    default: return column.role || column.key;
  }
}

/** Filtering and grouping only project the already loaded page. Keep column
 * and button identities while a status snapshot replaces the card objects. */
export function TeamBoard(props: { view: TeamView; selected: number | null; onSelect: (node: number) => void; onBlank: (e: MouseEvent) => void }) {
  const [query, setQuery] = createSignal("");
  const [issues, setIssues] = createSignal(false);
  const team = createMemo(() => props.view.bar.id);
  createEffect(on(team, () => { setQuery(""); setIssues(false); }, { defer: true }));
  const columns = createMemo(() => new Map(boardColumns(props.view).map(c => [c.key, c])));
  const cards = createMemo(() => props.view.groups.flatMap(g => g.cards));
  const phases = createMemo(() => [...new Set(cards().map(t => t.phase ?? 0))].sort((a,b) => a - b));
  const grouped = () => phases().length > 1 && !!teamPlanPreferences.get(team()).groupPhases;
  const found = createMemo(() => {
    const needle = query().trim().toLowerCase();
    return new Map(cards().filter(t => (!issues() || planProblem(t)) && (!needle ||
      [t.title, "#" + t.node, t.role, t.holder, t.assignee, t.implementer, t.pipeline].some(s => s?.toLowerCase().includes(needle))))
      .map(t => [t.node, t]));
  });
  const matches = (t: TeamCard, phase: number) => found().has(t.node) && (phase < 0 || phase === (t.phase ?? 0));
  return <div class="team-board" data-team-board onClick={props.onBlank}>
    <Show when={cards().length} fallback={<div class="empty team-empty"><Icon name="list-todo" size={24} /><h3>{tr("The queue is empty.")}</h3><p>{tr("Send a task to the team from the task board.")}</p></div>}>
      <div class="team-board-tools">
        <label><Icon name="search" size={13} /><TextInput type="search" historyKey={team()} value={query()} placeholder={tr("Find task")} aria-label={tr("Find task")} onInput={e => setQuery(e.currentTarget.value)} /></label>
        <button type="button" class="btn small" aria-pressed={issues()} onClick={() => setIssues(!issues())}>{tr("Problems")}</button>
        <Show when={phases().length > 1}><button type="button" class="btn small" aria-pressed={grouped()} onClick={() => teamPlanPreferences.update(team(), { groupPhases: !grouped() })}>{tr("Group by phase")}</button></Show>
      </div>
      <Show when={found().size} fallback={<p role="status">{tr("No tasks on this page match these filters.")}</p>}>
        <For each={grouped() ? phases() : [-1]}>{phase =>
          <Show when={phase < 0 || cards().some(t => matches(t, phase))}>
            <Show when={phase >= 0}><h3 class="team-board-phase">{phase ? tr("Phase %1", phase) : tr("Queue")}</h3></Show>
            <div class="team-board-columns">
              <For each={[...columns().keys()]}>{key => {
                const group = () => columns().get(key)!;
                const nodes = createMemo(() => group().cards.filter(t => matches(t, phase)).map(t => t.node));
                return <section class="team-column" data-group={key}>
                  <h3><Show when={group().kind}><Icon name={group().kind === "review" ? "search-check" : group().kind === "test" ? "flask-conical" : "git-merge"} size={12} /></Show><span>{columnLabel(group())}</span><span class="count">{nodes().length}</span></h3>
                  <div class="team-column-cards">
                    <For each={nodes()} fallback={<p class="team-column-empty">—</p>}>{node =>
                      <TeamTaskCard task={found().get(node)!} members={props.view.members} selected={props.selected === node} onSelect={() => props.onSelect(node)} />
                    }</For>
                  </div>
                </section>;
              }}</For>
            </div>
          </Show>
        }</For>
      </Show>
    </Show>
  </div>;
}
