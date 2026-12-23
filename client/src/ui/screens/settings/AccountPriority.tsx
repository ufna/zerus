import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { inTauri } from "../../../bridge";
import { tr, trNoop } from "../../../i18n";
import { accountsPage, loadAccounts } from "../../../store/accounts";
import { projectsPage, loadProjects } from "../../../store/projects";
import type { AccountChain, AccountPriority } from "../../../store/maintenance";
import { Icon } from "../../lib/icons";
import { Check, Group, Select } from "./ui";

const empty: AccountChain = { order: [], switch_on_limit: false };
const initial: AccountPriority = { global: {}, projects: {} };

export function AccountOrder(props: {
  value?: AccountPriority; disabled: boolean; recovery: boolean; change(value: AccountPriority): void;
}) {
  const [project, selectProject] = createSignal("");
  const [agent, selectAgent] = createSignal("codex");
  const priority = () => props.value ?? initial;
  const override = () => priority().projects[project()]?.[agent()];
  const inherited = () => !!project() && !override();
  const chain = () => override() ?? priority().global[agent()] ?? empty;
  const order = () => chain().order;
  const locked = () => props.disabled || inherited();
  onMount(() => {
    if (inTauri()) { void loadAccounts(); void loadProjects(); }
  });

  const scopes = createMemo(() => {
    const labels = new Map(projectsPage().projects.filter((p) => p.accessible).map((p) => [p.id, p.name]));
    for (const id of Object.keys(priority().projects)) if (!labels.has(id)) labels.set(id, id);
    return [{ value: "", label: tr("Global order") }, ...Array.from(labels, ([value, name]) =>
      ({ value, label: priority().projects[value]?.[agent()] ? tr("%1 (custom order)", name) : name }))];
  });
  const labels = createMemo(() => {
    const names = new Map<string, string>();
    for (const account of accountsPage().accounts) {
      if (account.provider !== agent()) continue;
      for (const m of account.members) {
        const key = m.priority_key || m.id;
        const label = account.label || m.label || m.id;
        if (!names.has(key)) names.set(key, key === m.id ? tr("%1 (profile %2)", label, m.id) : label);
      }
    }
    return names;
  });
  const additions = () => [{ value: "", label: tr("Add account") },
    ...Array.from(labels(), ([value, label]) => ({ value, label })).filter((item) => !order().includes(item.value))];

  function write(next?: AccountChain) {
    const { global, projects } = priority();
    const id = project();
    const rules = { ...(id ? projects[id] : global) };
    if (next && (id || next.order.length)) rules[agent()] = next;
    else delete rules[agent()];
    if (!id) return props.change({ global: rules, projects });
    const updated = { ...projects };
    if (Object.keys(rules).length) updated[id] = rules;
    else delete updated[id];
    props.change({ global, projects: updated });
  }
  function update(ids: string[]) {
    write({ order: ids, switch_on_limit: ids.length > 1 && chain().switch_on_limit });
  }
  function move(index: number, by: number) {
    const ids = [...order()];
    const [item] = ids.splice(index, 1);
    if (by) ids.splice(index + by, 0, item);
    update(ids);
  }

  return <Group anchor="account-order" title={trNoop("Account priority")}
    hint={trNoop("New sessions use the first available account on the selected computer. A manual choice wins. An empty order keeps the usual defaults.")}>
    <div class="rec-rule account-order">
      <div class="account-order-fields">
        <Select label={trNoop("Agent")} value={agent()} onChange={selectAgent}
          options={[{ value: "codex", label: "Codex" }, { value: "claude", label: "Claude" }, { value: "kimi", label: "Kimi" }]} />
        <Select label={trNoop("Project")} value={project()} onChange={selectProject} options={scopes()} />
      </div>
      <Show when={project()}>
        <Check label={trNoop("Override the global order for this project")} checked={!inherited()} disabled={props.disabled}
          onChange={(on) => write(on ? { ...chain(), order: [...order()] } : undefined)} />
      </Show>
      <ol class="account-order-list">
        <For each={order()}>{(id, index) => <li>
          <span class="muted">{index() + 1}</span>
          <span class="grow" title={labels().get(id) || id}>{labels().get(id) || tr("Unavailable (%1)", id.slice(0, 20))}</span>
          <For each={[-1, 1, 0]}>{(by) => {
            const title = by < 0 ? tr("Move up") : by > 0 ? tr("Move down") : tr("Remove");
            return <button type="button" class="icon-btn" title={title} aria-label={title} disabled={locked() || index() + by < 0 || index() + by >= order().length}
              onClick={() => move(index(), by)}><Icon name={by < 0 ? "arrow-up" : by > 0 ? "arrow-down" : "x"} size={15} /></button>;
          }}</For>
        </li>}</For>
      </ol>
      <Select label={trNoop("Add account")} value="" disabled={locked() || additions().length < 2}
        options={additions()} onChange={(value) => { if (value && !order().includes(value)) update([...order(), value]); }} />
      <Show when={agent() === "codex"}>
        <Check label={trNoop("On a Codex usage limit, continue on the next account")} checked={chain().switch_on_limit}
          disabled={locked() || order().length < 2} onChange={(on) => write({ order: [...order()], switch_on_limit: on })} />
        <p class="set-hint">{tr("Copies the conversation to the next available account and sends one continuation. The original stays open. At the end of the order, the session limit rule applies.")}</p>
        <Show when={!props.recovery}><p class="set-hint">{tr("Switching requires automatic recovery and the session usage limit rule.")}</p></Show>
      </Show>
    </div>
  </Group>;
}
