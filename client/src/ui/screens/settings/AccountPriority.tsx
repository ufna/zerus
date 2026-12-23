import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { inTauri } from "../../../bridge";
import { tr, trNoop } from "../../../i18n";
import { accountsPage, loadAccounts } from "../../../store/accounts";
import { projectsPage, loadProjects } from "../../../store/projects";
import type { AccountChain, AccountPriority, PriorityMode } from "../../../store/maintenance";
import { setPage } from "../../../store/ui";
import { Icon } from "../../lib/icons";
import { TextInput } from "../../lib/TextField";
import { agentLabel } from "../../sessions/switch-ui";
import { Check, Group, Select } from "./ui";
import { agents, catalog, emptyPriority, mixed, mode, modeLabel, orderText, priorityDestination, projectBadge, provider } from "./priority";

const empty: AccountChain = { order: [], switch_on_limit: false };
const modes: PriorityMode[] = ["inherit", "custom", "off"];

export function AccountOrder(props: {
  value?: AccountPriority; disabled: boolean; recovery: boolean; change(value: AccountPriority): void;
}) {
  const target = priorityDestination();
  const [project, selectProject] = createSignal(target?.project ?? "");
  const [agent, selectAgent] = createSignal(target?.agent ?? "codex");
  const [query, search] = createSignal("");
  const [deleting, confirmDelete] = createSignal(false);
  const priority = () => props.value ?? emptyPriority;
  const paused = () => priority().paused_projects ?? [];
  const active = () => !priority().paused && !paused().includes(project());
  const custom = () => priority().projects[project()]?.[agent()];
  const global = () => priority().global[agent()] ?? empty;
  const scope = () => mode(priority(), project(), agent());
  const chain = () => scope() === "inherit" ? global() : custom() ?? global();
  const order = () => chain().order;
  const locked = () => props.disabled || scope() !== "custom";
  const changes = () => mixed(agent(), order());
  const catalogs = createMemo(() => Object.fromEntries(agents.map(id => [id, catalog(accountsPage().accounts, id)])));
  const entries = () => catalogs()[agent()];
  const start = () => agentLabel(agent());
  const slot = (id: string) => provider(agent(), id);
  const reason = () => !active() ? priority().paused ? tr("Paused globally") : tr("Priority paused")
    : !props.recovery ? tr("Switching requires automatic recovery and the session usage limit rule.")
    : order().length < 2 ? tr("Switching requires two accounts.")
    : changes() && !chain().allow_agent_change && order().filter(id => slot(id) === agent()).length < 2 ? tr("Agent change off") : "";
  onMount(() => {
    if (inTauri()) { void loadAccounts(); void loadProjects(); }
  });

  const scopes = createMemo(() => {
    const labels = new Map(projectsPage().projects.filter(p => p.accessible).map(p => [p.id, p.name]));
    for (const id of [...Object.keys(priority().projects), ...paused(), project()]) if (id && !labels.has(id)) labels.set(id, id);
    return Array.from(labels, ([id, name]) => ({ id, name, badge: projectBadge(priority(), id) }));
  });
  const exceptions = createMemo(() => scopes().filter(p => p.badge));
  const options = createMemo(() => [{ value: "", label: tr("Global order") }, ...scopes().map(p =>
    ({ value: p.id, label: p.badge ? p.name + " — " + p.badge : p.name }))]);
  const additions = createMemo(() => [{ value: "", label: tr("Add to order") },
    ...Array.from(entries(), ([value, item]) => ({ value, label: agentLabel(slot(value)) + " — " + item.name +
      (item.machines.length ? " (" + item.machines.join(", ") + ")" : "") }))
      .filter(item => !order().includes(item.value) && (order().length || slot(item.value) === agent()))]);

  function choose(id: string, start: string) {
    confirmDelete(false);
    selectProject(id);
    selectAgent(start);
  }
  function write(next?: AccountChain) {
    const policy = priority();
    const id = project();
    const rules = { ...(id ? policy.projects[id] : policy.global) };
    if (next && (id || next.order.length || next.switch_on_limit)) rules[agent()] = next;
    else delete rules[agent()];
    if (!id) return props.change({ ...policy, global: rules });
    const updated = { ...policy.projects };
    if (Object.keys(rules).length) updated[id] = rules;
    else delete updated[id];
    props.change({ ...policy, projects: updated });
  }
  function changeMode(value: PriorityMode) {
    confirmDelete(false);
    if (!custom() && value === "inherit") return;
    // A project starts with a copy of the order, never a copy of consent.
    write({ ...(custom() ?? { order: [...global().order], switch_on_limit: false }), mode: value });
  }
  function update(ids: string[]) {
    // A changed destination requires renewed consent to share conversation context.
    write({ ...chain(), order: ids, allow_agent_change: false });
  }
  function canMove(index: number, to: number) {
    if (locked() || index < 0 || to < -1 || to >= order().length || to === index) return false;
    return order().length === 1 || slot(order()[to === 0 ? index : index === 0 ? 1 : 0]) === agent();
  }
  function move(index: number, to: number) {
    if (!canMove(index, to)) return;
    const ids = [...order()];
    const [item] = ids.splice(index, 1);
    if (to >= 0) ids.splice(to, 0, item);
    update(ids);
    queueMicrotask(() => list?.children[to < 0 ? Math.min(index, ids.length - 1) : to]?.querySelector<HTMLElement>(".priority-account")?.focus());
  }
  let list: HTMLOListElement | undefined;
  let dragging = "";
  return <>
    <Group anchor="account-order">
      <div class="rec-rule account-order">
        <Check label={trNoop("Use account priority")} checked={!priority().paused} disabled={props.disabled}
          onChange={on => props.change({ ...priority(), paused: !on })} />
        <p class="set-hint">{tr("Pausing priority stops automatic selection and account switching in every project. Saved orders are kept.")}</p>
        <div class="priority-scope">
          <strong>{tr("Project")}</strong>
          <Select label={trNoop("Project")} value={project()} onChange={id => choose(id, agent())} options={options()} />
          <Show when={project()}><button class="btn small" onClick={() => choose("", agent())}>{tr("Global order")}</button></Show>
        </div>
        <Show when={project()}>
          <Check label={trNoop("Use priority in this project")} checked={!paused().includes(project())} disabled={props.disabled}
            onChange={on => props.change({ ...priority(), paused_projects: on ? paused().filter(id => id !== project()) : [...paused(), project()] })} />
        </Show>
        <Show when={!active()}><strong class="priority-warn">{reason()}</strong></Show>
      </div>
    </Group>
    <Group title={trNoop("Starting agent")}>
      <div class="rec-rule account-order">
        <div class="priority-tabs" role="group" aria-label={tr("Starting agent")}>
          <For each={agents}>{id => <button aria-pressed={agent() === id} onClick={() => choose(project(), id)}>
            {agentLabel(id)}<Show when={project()}><small>{modeLabel(mode(priority(), project(), id))}</small></Show>
          </button>}</For>
        </div>
        <Show when={project()}>
          <div class="priority-tabs" role="group" aria-label={tr("Project priority")}>
            <For each={modes}>{key => <button aria-pressed={scope() === key} disabled={props.disabled}
              onClick={() => changeMode(key)}>{modeLabel(key)}</button>}</For>
          </div>
          <Show when={scope() === "inherit"}><p class="set-hint">{tr("Follows the global order and its switching permissions.")}</p></Show>
          <Show when={scope() === "off"}><p class="set-hint">{tr("New sessions use the machine default. Automatic switching is off.")}</p></Show>
          <Show when={custom() && scope() !== "custom"}>
            <p class="set-hint">{tr("Saved order")} — {orderText(custom()!.order, agent(), entries()) || tr("Empty")}</p>
          </Show>
        </Show>
        <Show when={scope() !== "off"}>
          <p class="set-hint">{tr("Starting %1 uses the first available %1 account on this computer. Other agents are only for switching after a limit.", start())}</p>
          <ol class="account-order-list" ref={list}>
            <For each={order()} fallback={<li class="muted">{tr("Add a %1 account first. Until then the machine default applies.", start())}</li>}>{(id, index) => {
              const entry = () => entries().get(id);
              const here = () => slot(id);
              const prev = () => index() ? slot(order()[index() - 1]) : here();
              return <li>
                <Show when={prev() !== here()}>
                  <div class="priority-warn" role="note"><Icon name="triangle-alert" size={15} />
                    {tr("Agent change from %1 to %2", agentLabel(prev()), agentLabel(here()))}</div>
                </Show>
                <div class="priority-account" tabindex={locked() ? -1 : 0} draggable={!locked()} data-shortcut-claims="Alt+Up Alt+Down"
                  onDragStart={e => { dragging = id; e.dataTransfer?.setData("application/x-zerus-account-order", id); }}
                  onDragEnd={() => { dragging = ""; }}
                  onDragOver={e => { if (dragging && canMove(order().indexOf(dragging), index())) e.preventDefault(); }}
                  onDrop={e => { e.preventDefault(); if (dragging) move(order().indexOf(dragging), index()); dragging = ""; }}
                  onKeyDown={e => {
                    if (!e.altKey || !["ArrowUp", "ArrowDown"].includes(e.key)) return;
                    e.preventDefault(); e.stopPropagation();
                    const to = index() + (e.key === "ArrowUp" ? -1 : 1);
                    if (to >= 0) move(index(), to);
                  }}>
                  <span class="muted">{index() + 1}</span><b>{agentLabel(here())}</b>
                  <div class="grow"><div class="ell" title={entry()?.name || id}>{entry()?.name || tr("Unavailable (%1)", id.slice(0, 20))}</div>
                    <small class="muted" classList={{ "priority-warn": !entry()?.available }}>
                      {entry()?.machines.join(", ")} {!entry()?.available ? tr("Availability unconfirmed") : ""}
                    </small></div>
                  <Show when={!locked()}><For each={[-1, 1, 0]}>{by => {
                    const title = by < 0 ? tr("Move up") : by > 0 ? tr("Move down") : tr("Remove");
                    const to = () => by ? index() + by : -1;
                    return <button type="button" class="icon-btn" title={title} aria-label={title}
                      disabled={by < 0 && !index() || !canMove(index(), to())}
                      onClick={() => move(index(), to())}><Icon name={by < 0 ? "arrow-up" : by > 0 ? "arrow-down" : "x"} size={15} /></button>;
                  }}</For></Show>
                </div>
              </li>;
            }}</For>
          </ol>
          <Show when={!locked()}>
            <div class="priority-scope">
              <Select label={trNoop("Add to order")} value="" disabled={additions().length < 2 || order().length >= 64}
                options={additions()} onChange={id => { if (id && !order().includes(id)) update([...order(), id]); }} />
              <Show when={additions().length < 2}><button class="btn small" onClick={() => setPage("accounts")}>{tr("Open Accounts")}</button></Show>
            </div>
          </Show>
          <Check label={trNoop("Continue on the next available account at a usage limit")} checked={chain().switch_on_limit}
            disabled={locked()} onChange={on => write({ ...chain(), switch_on_limit: on, allow_agent_change: false })} />
          <Show when={changes()}>
            <div class="agent-change-note">
              <strong class="priority-warn"><Icon name="triangle-alert" size={16} />{tr("Agent change")}</strong>
              <p>{tr("A different agent starts a new conversation in this folder and receives a link to read the original. The original stays open.")}</p>
              <Check label={trNoop("Allow automatic changes of agent in this order")} checked={!!chain().allow_agent_change}
                disabled={locked() || !chain().switch_on_limit} onChange={on => write({ ...chain(), allow_agent_change: on })} />
              <p>{chain().allow_agent_change ? tr("Editing the order will reset this permission.") : tr("Other agents will be skipped.")}</p>
            </div>
          </Show>
          <Show when={chain().switch_on_limit}>
            <Show when={reason()}><strong class="priority-warn">{tr("Switch inactive")} — {reason()}</strong></Show>
            <p class="set-hint">{tr("Codex and Claude copy history between their own accounts. Kimi receives a link. Zerus sends one continuation, keeps the original open and uses normal recovery at the end of the order.")}</p>
          </Show>
        </Show>
        <Show when={custom()}>
          <div class="priority-scope">
            <Show when={deleting()} fallback={<button class="btn small ghost" disabled={props.disabled} onClick={() => confirmDelete(true)}>{tr("Delete custom order")}</button>}>
              <span>{tr("Delete the saved order and use the global rule?")}</span>
              <button class="btn small" onClick={() => confirmDelete(false)}>{tr("Cancel")}</button>
              <button class="btn small" disabled={props.disabled} onClick={() => { write(); confirmDelete(false); }}>{tr("Delete")}</button>
            </Show>
          </div>
        </Show>
      </div>
    </Group>
    <Group title={tr("Project exceptions (%1)", exceptions().length)}>
      <div class="rec-rule">
        <Show when={exceptions().length} fallback={<p class="set-hint">{tr("All projects follow the global order.")}</p>}>
          <TextInput class="field" placeholder={tr("Search projects")} value={query()} onInput={e => search(e.currentTarget.value)} />
          <div class="priority-exceptions"><For each={exceptions().filter(p => p.name.toLowerCase().includes(query().toLowerCase()))}>{p =>
            <button onClick={e => { choose(p.id, Object.keys(priority().projects[p.id] ?? {})[0] ?? agent());
              e.currentTarget.closest(".set-content")?.querySelector('[data-setting="account-order"]')?.scrollIntoView({ block: "start" }); }}>
              <div class="grow">
                <div><b>{p.name}</b> — {p.badge}</div>
                <For each={agents.filter(id => priority().projects[p.id]?.[id])}>{id => {
                  const rule = () => priority().projects[p.id][id];
                  const scope = () => mode(priority(), p.id, id);
                  const text = () => orderText(rule().order, id, catalogs()[id]);
                  const enabled = () => props.recovery && !priority().paused && !paused().includes(p.id) &&
                    scope() === "custom" && rule().switch_on_limit && rule().order.length > 1;
                  return <div class="priority-summary">
                    <span>{agentLabel(id)} — {modeLabel(scope())}</span>
                    <Show when={scope() === "custom"}>
                      <span class="ell muted" title={text()}>{text()}</span>
                      <Show when={rule().switch_on_limit}><span>{enabled() ? tr("Switch on limit") : tr("Switch inactive")}</span></Show>
                      <Show when={mixed(id, rule().order)}><span class="priority-warn"><Icon name="triangle-alert" size={14} />
                        {enabled() && rule().allow_agent_change ? tr("Agent change") : tr("Agent change off")}</span></Show>
                    </Show>
                  </div>;
                }}</For>
              </div>
              <Icon name="chevron-right" size={14} />
            </button>
          }</For></div>
        </Show>
      </div>
    </Group>
  </>;
}
