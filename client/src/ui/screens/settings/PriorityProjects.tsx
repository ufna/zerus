import { createEffect, createMemo, createSignal, For, on, Show, untrack } from "solid-js";
import { tr } from "../../../i18n";
import type { Project } from "../../../types";
import type { AccountPriority } from "../../../store/maintenance";
import { setPage, type PriorityTarget } from "../../../store/ui";
import { projectsPage } from "../../../store/projects";
import { CatalogSearch } from "../../components/CatalogSearch";
import { ProjectLabel } from "../../components/ProjectLabel";
import { Icon } from "../../lib/icons";
import { createProjectList, ProjectPager } from "../ProjectList";
import { shownProjects } from "../projects-ui";
import { hasOverride, priorityOrigin, projectBadge } from "./priority";

export function PriorityProjects(props: {
  from: PriorityTarget["from"]; browsing: boolean; close(): void;
  policy: AccountPriority; current: string; choose(id: string): void;
}) {
  const [overrides, filter] = createSignal(false);
  const catalog = createMemo(() => new Map(shownProjects(projectsPage(), false).map(p => [p.id, p])));
  // Retain rules even when the catalog is unavailable or the project was removed.
  const missing = createMemo(() => catalog().has(props.current) ? "" : props.current);
  const byId = createMemo(() => {
    const rows = new Map(catalog());
    for (const id of [...Object.keys(props.policy.projects), ...(props.policy.paused_projects ?? []), missing()]) {
      if (id && !rows.has(id)) rows.set(id, { id, name: id, folders: [], color: null, palette: 0, accessible: true, is_default: false });
    }
    return rows;
  });
  const projects = createMemo(() => Array.from(byId().values()));
  const special = createMemo(() => {
    const ids = new Set(props.policy.paused_projects);
    for (const id of Object.keys(props.policy.projects)) if (hasOverride(props.policy, id)) ids.add(id);
    return projects().filter(p => ids.has(p.id));
  });
  const list = createProjectList(() => overrides() ? special() : projects(), () => props.current, p => props.choose(p.id));
  let side!: HTMLElement, rows!: HTMLUListElement;
  createEffect(on(() => props.browsing, browsing => {
    if (browsing) queueMicrotask(() => side.querySelector<HTMLInputElement>("input[type=search]")?.focus());
  }));
  createEffect(on([list.offset, list.filter, overrides], () => { rows.scrollTop = 0; }));
  const selected = () => rows.querySelector<HTMLButtonElement>(".proj-item.on");
  createEffect(on(() => list.position().get(props.current), () => {
    queueMicrotask(() => selected()?.scrollIntoView?.({ block: "nearest" }));
  }));
  function open(p?: Project) {
    if (!p) return;
    props.choose(p.id);
    queueMicrotask(() => selected()?.focus());
  }
  return <aside class="priority-side" ref={side} onKeyDown={e => {
    if (props.browsing && e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      e.stopPropagation();
      props.close();
    }
  }}>
    <div class="priority-side-title">
      <button class="icon-btn priority-side-close" aria-label={tr("Back to order")} onClick={props.close}>
        <Icon name="chevron-left" size={16} />
      </button>
      <button class="icon-btn priority-side-back" title={priorityOrigin(props.from)} aria-label={priorityOrigin(props.from)} onClick={() => setPage(props.from)}>
        <Icon name="chevron-left" size={16} />
      </button>
      <h2>{tr("Account priority")}</h2>
    </div>
    <button class="priority-link" aria-current={!props.current} onClick={() => props.choose("")}>
      <Icon name="list-ordered" size={15} />
      <span class="grow"><b>{tr("Global settings")}</b>
        <small class={props.policy.paused ? "priority-warn" : "priority-ok"}>{props.policy.paused ? tr("Priority off") : tr("Priority on")}</small>
      </span>
      <Show when={!props.current}><Icon name="chevron-right" size={14} /></Show>
    </button>
    <div class="priority-filter">
      <b class="grow">{tr("Projects")}</b>
      <button aria-pressed={overrides()} onClick={() => { filter(!overrides()); list.resetPage(); }}>{tr("Overrides (%1)", special().length)}</button>
    </div>
    <CatalogSearch label={tr("Search projects and folders")} value={list.query()} onChange={list.search}
      openFirst={() => open(list.listed()[0])} />
    <ul class="proj-list priority-projects" ref={rows} role="listbox" aria-label={tr("Projects")} tabindex="-1"
      onKeyDown={e => list.onKey(e, open)}>
      <For each={list.pageIds()}>{id => {
        const p = createMemo<Project>(last => byId().get(id) ?? last, untrack(() => byId().get(id)!));
        const badge = () => projectBadge(props.policy, id);
        return <li role="option" aria-selected={id === props.current} aria-setsize={list.listed().length} aria-posinset={(list.position().get(id) ?? 0) + 1}>
          <button class="proj-item" classList={{ on: id === props.current, remote: !catalog().has(id) }} data-id={id}
            tabindex={id === list.tabStop() ? 0 : -1} title={p().name + " — " + (badge() || tr("Global rules"))} onClick={() => props.choose(id)}>
            <ProjectLabel project={p()} detail={badge()} />
          </button>
        </li>;
      }}</For>
    </ul>
    <Show when={!list.listed().length}><p role="status" class="catalog-empty">{tr("No matching projects")}</p></Show>
    <ProjectPager list={list} />
  </aside>;
}
