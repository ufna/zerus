import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js";
import { tr } from "../../../i18n";
import type { AccountPriority } from "../../../store/maintenance";
import { setPage } from "../../../store/ui";
import { projectsPage } from "../../../store/projects";
import { Icon } from "../../lib/icons";
import { TextInput } from "../../lib/TextField";
import { agentLabel } from "../../sessions/switch-ui";
import { agents, mode } from "./priority";

export function PriorityProjects(props: { policy: AccountPriority; current: string; choose(id: string): void }) {
  const [query, search] = createSignal("");
  const [overrides, filter] = createSignal(false);
  const [page, go] = createSignal(0);
  const size = 100;
  const projects = createMemo(() => {
    const policy = props.policy;
    const names = new Map(projectsPage().projects.filter(p => p.accessible).map(p => [p.id, p.name]));
    const paused = new Set(policy.paused_projects);
    for (const id of [...Object.keys(policy.projects), ...paused, props.current]) if (id && !names.has(id)) names.set(id, id);
    return Array.from(names, ([id, name]) => {
      const rules = agents.filter(a => mode(policy, id, a) !== "inherit");
      const summary = rules.map(a => mode(policy, id, a) === "off" ? tr("%1 off", agentLabel(a)) : tr("%1 custom", agentLabel(a)));
      const label = paused.has(id) ? tr("Project off") : summary.join(", ") || (policy.projects[id] ? tr("Global rules, saved order") : tr("Global rules"));
      return { id, name, label, off: paused.has(id), custom: rules.length > 0 };
    });
  });
  const special = createMemo(() => projects().filter(p => p.custom || p.off));
  const results = createMemo(() => {
    const term = query().toLocaleLowerCase().trim();
    return (overrides() ? special() : projects()).filter(p => !term || p.name.toLocaleLowerCase().includes(term) || p.id.toLocaleLowerCase().includes(term));
  });
  const last = () => Math.max(0, Math.ceil(results().length / size) - 1);
  const offset = () => Math.min(page(), last()) * size;
  let list!: HTMLDivElement;
  createEffect(on([query, overrides], () => { go(0); list.scrollTop = 0; }, { defer: true }));
  createEffect(on(offset, () => { list.scrollTop = 0; }));
  createEffect(on(() => results().findIndex(p => p.id === props.current), index => {
    if (index < 0) return;
    go(Math.floor(index / size));
    queueMicrotask(() => list.querySelector('[aria-current=true]')?.scrollIntoView?.({ block: "nearest" }));
  }));
  return <aside class="priority-side">
    <div class="priority-side-title">
      <button class="icon-btn" title={tr("Accounts")} aria-label={tr("Accounts")} onClick={() => setPage("accounts")}>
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
      <button aria-pressed={overrides()} onClick={() => filter(!overrides())}>{tr("Overrides (%1)", special().length)}</button>
    </div>
    <label class="priority-search"><Icon name="search" size={14} />
      <TextInput type="search" aria-label={tr("Find project")} placeholder={tr("Find project")} value={query()} onInput={e => search(e.currentTarget.value)} />
    </label>
    <div class="priority-projects" ref={list}>
      <For each={results().slice(offset(), offset() + size)} fallback={<div class="catalog-empty">{tr("No matching projects")}</div>}>{p =>
        <button class="priority-link" aria-current={p.id === props.current} title={p.name + " — " + p.label} onClick={() => props.choose(p.id)}>
          <Icon name="folder" size={15} />
          <span class="grow"><b class="ell">{p.name}</b>
            <small classList={{ "priority-warn": p.off, "priority-custom": !p.off && p.custom }}>{p.label}</small>
          </span>
          <Show when={p.id === props.current}><Icon name="chevron-right" size={14} /></Show>
        </button>
      }</For>
    </div>
    <Show when={last() > 0}><div class="priority-pager">
      <button class="icon-btn" aria-label={tr("Previous page")} disabled={!offset()} onClick={() => go(page() - 1)}><Icon name="chevron-left" /></button>
      <span>{Math.min(page(), last()) + 1} / {last() + 1}</span>
      <button class="icon-btn" aria-label={tr("Next page")} disabled={page() >= last()} onClick={() => go(page() + 1)}><Icon name="chevron-right" /></button>
    </div></Show>
  </aside>;
}
