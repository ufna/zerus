import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { inTauri } from "../../../bridge";
import { tr, trNoop } from "../../../i18n";
import { accountsPage, loadAccounts } from "../../../store/accounts";
import { projectsPage, loadProjects } from "../../../store/projects";
import type { AccountChain, AccountPriority, PriorityMode } from "../../../store/maintenance";
import { setPage, type PriorityTarget } from "../../../store/ui";
import { Dropdown, type DropdownOption } from "../../lib/Dropdown";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";
import { PriorityProjects } from "./PriorityProjects";
import { agentLabel } from "../../sessions/switch-ui";
import { Check, Switch, Select } from "./ui";
import { agents, catalog, emptyPriority, mixed, mode, modeLabel, orderText, priorityOrigin, machineNames, provider, preview, readiness } from "./priority";

const empty: AccountChain = { order: [], switch_on_limit: false };
const modes: PriorityMode[] = ["inherit", "custom", "off"];

export function AccountOrder(props: {
  target?: PriorityTarget; value?: AccountPriority; disabled: boolean; recovery: boolean; change(value: AccountPriority): void;
}) {
  const target = props.target;
  const from = target?.from ?? "accounts";
  const [project, selectProject] = createSignal(target?.project ?? "");
  const [agent, selectAgent] = createSignal(agents.find(a => a === target?.agent) ?? "codex");
  const [computer, pick] = createSignal<string>();
  const [browsing, browse] = createSignal(false);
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
  const entries = createMemo(() => catalog(accountsPage().accounts, agent()));
  const start = () => agentLabel(agent());
  const slot = (id: string) => provider(agent(), id);
  const reason = () => !active() ? priority().paused ? tr("Paused globally") : tr("Priority paused")
    : !props.recovery ? tr("Switching requires automatic recovery and the session usage limit rule.")
    : order().length < 2 ? tr("Switching requires two accounts.")
    : changes() && !chain().allow_agent_change && order().filter(id => slot(id) === agent()).length < 2 ? tr("Agent change off") : "";
  const [unavailable, setUnavailable] = createSignal(false);
  async function refresh() {
    setUnavailable(false);
    const results = await Promise.allSettled([loadAccounts(), loadProjects()]);
    setUnavailable(results.some(result => result.status === "rejected"));
  }
  onMount(() => { if (inTauri()) void refresh(); });

  const projectInfo = createMemo(() => projectsPage().projects.find(p => p.id === project()));
  const title = () => project() ? projectInfo()?.name || project() : tr("Global settings");
  const hosts = () => accountsPage().hosts ?? [];
  const host = createMemo(() => unavailable() ? undefined : hosts().find(h => h.computer === computer()) ??
    hosts().find(h => h.online && !h.computer) ?? hosts().find(h => h.online) ?? hosts()[0]);
  const hostOptions = createMemo(() => hosts().map(h => ({ value: h.computer, label: h.online ? h.name : tr("%1 (offline)", h.name) })));
  const launch = createMemo(() => !active() || scope() === "off" || !order().length
    ? { title: tr("Machine default"), note: !active() ? reason() : tr("Manual account choices take precedence.") }
    : preview(order(), agent(), entries(), host()));
  const editable = () => scope() === "custom";
  const master = () => project() ? !paused().includes(project()) : !priority().paused;
  const masterLabel = () => project() ? tr("Use priority in %1", title()) : tr("Use account priority");
  function toggle(on: boolean) {
    if (!project()) props.change({ ...priority(), paused: !on });
    else props.change({ ...priority(), paused_projects: on ? paused().filter(id => id !== project()) : [...paused(), project()] });
  }
  function tabStatus(id: string) {
    if (!project()) return priority().global[id]?.order.length || tr("Not set");
    const value = mode(priority(), project(), id);
    return value === "custom" ? tr("Custom") : value === "inherit" ? tr("Global") : tr("Off");
  }
  const additions = createMemo(() => {
    const options: DropdownOption[] = [];
    const last = order().at(-1);
    const previous = last ? slot(last) : agent();
    const used = new Set(order());
    // The first slot belongs to the starting agent. Keep the same agent's
    // choices together and flag each possible handoff before it is added.
    const groups = last ? [previous, ...agents.filter(a => a !== previous)] : [previous];
    for (const type of groups) {
      const name = agentLabel(type);
      const handoff = previous !== type ? tr("Agent change from %1 to %2", agentLabel(previous), name) : "";
      let first = true;
      for (const [value, item] of entries()) {
        if (item.alias || used.has(value) || slot(value) !== type) continue;
        const detail = [name, item.plan, machineNames(item.machines)].filter(Boolean).join(" / ");
        const title = [item.name, detail, handoff].filter(Boolean).join(" — ");
        options.push({
          value, textValue: title,
          heading: first ? handoff || (last ? name : tr("Start with %1", name)) : undefined,
          label: () => <span class="priority-option" title={title}>
            <AgentTile agent={type} size={28} />
            <span class="grow"><b class="ell">{item.name}</b><small class="ell">{detail}</small></span>
            <Show when={handoff}><span class="priority-warn"><Icon name="triangle-alert" size={15} /></span></Show>
          </span>,
        });
        first = false;
      }
    }
    return options;
  });
  const openProject = async () => {
    const id = project();
    (await import("../../../store/organization")).setProjectToShow(id);
    setPage("projects");
  };
  let body!: HTMLElement, browseButton!: HTMLButtonElement;
  function closeBrowser() {
    browse(false);
    queueMicrotask(() => browseButton.focus());
  }
  function choose(id: string, start: typeof agents[number]) {
    confirmDelete(false);
    selectProject(id);
    selectAgent(start);
    if (browsing()) closeBrowser();
    body.scrollTop = 0;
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
    if (value === scope()) return;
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
  return <div class="catalog-layout priority-layout" classList={{ browsing: browsing() }} data-setting="account-order"
    onKeyDown={e => {
      if (browsing() && e.key === "Escape" && !e.isComposing) {
        e.preventDefault();
        e.stopPropagation();
        closeBrowser();
      }
    }}>
    <PriorityProjects from={from} browsing={browsing()} close={closeBrowser} policy={priority()} current={project()} choose={id => choose(id, agent())} />
    <section class="priority-body" ref={body}>
      <div class="priority-content">
        <header class="priority-head">
          <div class="grow">
            <div class="priority-path">
              <button onClick={() => setPage(from)}><Icon name="chevron-left" size={13} />{priorityOrigin(from)}</button>
              <span>/</span><button onClick={() => choose("", agent())}>{tr("Account priority")}</button>
            </div>
            <h1>{title()}</h1>
          </div>
          <button class="btn priority-browse" ref={browseButton} onClick={() => browse(true)}><Icon name="folder" size={15} />{tr("Choose a project")}</button>
          <Show when={projectInfo()?.accessible}>
            <button class="btn priority-project-settings" onClick={() => void openProject()}><Icon name="settings" size={15} />{tr("Project settings")}</button>
          </Show>
        </header>
        <Show when={unavailable()}>
          <div class="priority-warn"><span class="grow">{tr("Could not refresh accounts or projects. Your orders are still available.")}</span>
            <button type="button" class="btn small" onClick={() => void refresh()}>{tr("Retry")}</button>
          </div>
        </Show>
          <div class="priority-card priority-master">
            <div class="grow"><b>{masterLabel()}</b>
              <p>{project() ? tr("Applies to all agents in this project. Turning it off keeps your orders.")
                : tr("Turning this off pauses all orders and automatic switching, including project overrides.")}</p>
            </div>
            <Switch label={masterLabel()} checked={master()} disabled={props.disabled} onChange={toggle} />
          </div>
          <Show when={project() && priority().paused}>
            <button class="priority-warn" onClick={() => choose("", agent())}>{tr("Paused globally")} — {tr("Global settings")}<Icon name="chevron-right" size={14} /></button>
          </Show>
          <div class="priority-tabs" role="group" aria-label={tr("Starting agent")}>
            <For each={agents}>{id => <button aria-pressed={agent() === id} onClick={() => choose(project(), id)}>
              <AgentTile agent={id} size={26} />
              <span>{agentLabel(id)}<small>{tabStatus(id)}</small></span>
            </button>}</For>
          </div>
          <Show when={project()}>
            <div class="priority-modes" role="group" aria-label={tr("Project priority")}>
              <For each={modes}>{key => <button aria-pressed={scope() === key} disabled={props.disabled}
                onClick={() => changeMode(key)}>{modeLabel(key)}</button>}</For>
            </div>
            <Show when={scope() === "inherit"}><p>{tr("Follows the global order and its switching permissions.")}</p></Show>
            <Show when={scope() === "off"}><p>{tr("New sessions use the machine default. Automatic switching is off.")}</p></Show>
            <Show when={custom() && !editable()}>
              <p>{tr("Saved order")} — {orderText(custom()!.order, agent(), entries()) || tr("Empty")}</p>
            </Show>
          </Show>
          <Show when={scope() !== "off"}>
            <section class="priority-card">
              <div class="priority-order-head">
                <div class="grow"><b>{project() && editable() ? tr("Project order") : tr("Global order")}</b>
                  <p>{editable() ? tr("Zerus picks the first available account. Drag or use Alt + ↑ / ↓ to reorder.")
                    : tr("Choose Custom order to edit this project.")}</p>
                </div>
                <Show when={editable()} fallback={<button class="btn small" onClick={() => choose("", agent())}>{tr("Global settings")}</button>}>
                  <Show when={additions().length} fallback={<button class="btn small" onClick={() => setPage("accounts")}>{tr("Open Accounts")}</button>}>
                    <Dropdown class="set-select priority-add" aria-label={tr("Add to order")} actionLabel={"+ " + tr("Add to order")}
                      value={null} disabled={locked() || order().length >= 64}
                      options={additions()} onChange={id => { if (!locked() && id && !order().includes(id)) update([...order(), id]); }} />
                  </Show>
                </Show>
              </div>
          <ol class="account-order-list" ref={list}>
            <For each={order()} fallback={<li class="priority-empty muted">
              {editable() ? tr("Start with a %1 account. You can then add %2 or %3 for switching at a limit.",
                start(), ...agents.filter(a => a !== agent()).map(agentLabel)) : tr("Machine default")}
            </li>}>{(id, index) => {
              const entry = () => entries().get(id);
              const here = () => slot(id);
              const status = createMemo(() => readiness(entry(), host()));
              const detail = () => [changes() && agentLabel(here()), entry()?.plan, machineNames(entry()?.machines ?? [])].filter(Boolean).join(" / ");
              const arrow = (by: number) => {
                const title = by < 0 ? tr("Move up") : by > 0 ? tr("Move down") : tr("Remove");
                const to = () => by ? index() + by : -1;
                return <button type="button" class="icon-btn" title={title} aria-label={title}
                  disabled={by < 0 && !index() || !canMove(index(), to())}
                  onClick={() => move(index(), to())}><Icon name={by < 0 ? "arrow-up" : by > 0 ? "arrow-down" : "x"} size={15} /></button>;
              };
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
                  <div class="priority-rank">
                    <Show when={editable()}><Icon name="grip-vertical" size={14} /></Show>
                    <span>{index() + 1}</span>
                    <Show when={editable()}>{arrow(-1)}{arrow(1)}</Show>
                  </div>
                  <div class="priority-identity grow">
                    <AgentTile agent={here()} size={30} />
                    <div class="grow">
                      <b class="ell" title={entry()?.name || id}>{entry()?.name || tr("Unavailable (%1)", id.slice(0, 20))}</b>
                      <p class="ell" title={detail()}>{detail()}</p>
                    </div>
                  </div>
                  <span class="priority-state" classList={{ "priority-ok": status().state === "available", "priority-warn": status().state !== "available" }}>
                    <Icon name={status().state === "available" ? "check" : status().state === "limited" ? "clock" : "circle-alert"} size={14} />
                    {status().label}
                  </span>
                  <Show when={editable()}>{arrow(0)}</Show>
                </div>
              </li>;
            }}</For>
          </ol>
          <div class="priority-preview" aria-live="polite">
            <Icon name="monitor" size={16} />
            <div class="grow"><strong>{launch().title}</strong><p>{launch().note}</p></div>
            <Show when={host()}>
              <Select label={trNoop("Preview on computer")} value={host()!.computer} options={hostOptions()} onChange={pick} />
            </Show>
          </div>
        </section>
        <section class="priority-card priority-switch">
          <div class="priority-switch-head">
            <b class="grow">{tr("Continue on the next account at a %1 limit", start())}</b>
            <span class="priority-pill" classList={{ "priority-ok": chain().switch_on_limit && !reason() }}>
              {!chain().switch_on_limit ? tr("Off") : reason() ? tr("Inactive") : tr("On")}
            </span>
            <Switch label={tr("Continue on the next account at a %1 limit", start())} checked={chain().switch_on_limit}
              disabled={locked()} onChange={on => write({ ...chain(), switch_on_limit: on, allow_agent_change: false })} />
          </div>
          <p>{agent() === "kimi" ? tr("Kimi gets a link to the original conversation and one continuation. The original stays open.")
            : tr("At a confirmed limit, Zerus copies the chat to the next available %1 account and sends one continuation. The original stays open.", start())}
            {" "}{tr("At the end of the order, the session limit rule applies.")}</p>
          <Show when={changes()}>
            <div class="agent-change-note">
              <strong class="priority-warn"><Icon name="triangle-alert" size={16} />{tr("Agent change")}</strong>
              <p>{tr("A different agent starts a new conversation in this folder and receives a link to read the original. The original stays open.")}</p>
              <Check label={trNoop("Allow automatic changes of agent in this order")} checked={!!chain().allow_agent_change}
                disabled={locked() || !chain().switch_on_limit} onChange={on => write({ ...chain(), allow_agent_change: on })} />
              <p>{chain().allow_agent_change ? tr("Editing the order will reset this permission.") : tr("Other agents will be skipped.")}</p>
            </div>
          </Show>
          <Show when={chain().switch_on_limit && reason()}><strong class="priority-warn">{reason()}</strong></Show>
          <details>
            <summary>{tr("Recovery settings")}</summary>
            <p>{props.recovery ? tr("Session limit recovery is enabled.") : tr("Switching requires automatic recovery and the session usage limit rule.")}</p>
            <button class="btn small" onClick={() => void import("./sections").then(s => s.openSettings("recovery"))}>{tr("Automatic recovery")}</button>
          </details>
        </section>
        </Show>
        <div class="priority-help">
          <p class="grow">{tr("A manual choice always wins. Existing sessions keep their account.")}</p>
          <Show when={custom()}>
            <Show when={deleting()} fallback={<button class="priority-delete" disabled={props.disabled} onClick={() => confirmDelete(true)}>{tr("Delete custom order")}</button>}>
              <span>{tr("Delete the saved order and use the global rule?")}</span>
              <button class="btn small" onClick={() => confirmDelete(false)}>{tr("Cancel")}</button>
              <button class="btn small danger" disabled={props.disabled} onClick={() => { write(); confirmDelete(false); }}>{tr("Delete")}</button>
            </Show>
          </Show>
        </div>
      </div>
    </section>
  </div>;
}
