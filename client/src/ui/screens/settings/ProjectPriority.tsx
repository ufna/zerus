import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "../../../bridge";
import { tr } from "../../../i18n";
import { accountsPage, loadAccounts } from "../../../store/accounts";
import type { RecoveryForm } from "../../../store/maintenance";
import { openPriority } from "../../../store/ui";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";
import { agentLabel } from "../../sessions/switch-ui";
import { agents, catalog, emptyPriority, mixed, mode, modeLabel, orderText, provider } from "./priority";

// The project page shows only the saved policy. Its Edit links reuse the
// recovery writer, so there is no second draft or independent save path.
export function projectPriority() {
  const [form, set] = createSignal<RecoveryForm>();
  onMount(() => {
    if (!inTauri()) return;
    let closed = false, generation = 0;
    let stop: (() => void) | undefined;
    const read = () => {
      const request = ++generation;
      void invoke<{ form: RecoveryForm | null }>("recovery_load").then(result => {
        if (!closed && request === generation) set(result.form ?? undefined);
      }, () => {});
    };
    let last = "";
    void listen<{ order?: unknown }>("recovery-changed", ({ payload }) => {
      const current = JSON.stringify(payload?.order);
      if (current && current === last) return;
      last = current;
      read();
    }).then(off => {
      if (closed) { off(); return; }
      stop = off;
      read();
    }, read);
    void invoke("recovery_reload").catch(() => {});
    onCleanup(() => { closed = true; stop?.(); });
  });
  return form;
}

export function ProjectPriority(props: { id: string; form?: RecoveryForm }) {
  onMount(() => { if (inTauri()) void loadAccounts().catch(() => {}); });
  const edit = (agent = "codex") => openPriority({ from: "projects", project: props.id, agent });
  const policy = () => props.form?.account_priority ?? emptyPriority;
  const paused = () => policy().paused || policy().paused_projects?.includes(props.id);
  return <section class="catalog-box proj-priority">
    <div class="catalog-actions">
      <strong class="grow">{tr("Saved account order")}</strong>
      <Show when={paused()}><span class="priority-warn">{policy().paused ? tr("Paused globally") : tr("Priority paused")}</span></Show>
      <button class="btn small" onClick={() => edit()}><Icon name="list-ordered" size={14} />{tr("Edit priority")}</button>
    </div>
    <p class="muted">{!props.form ? tr("Open account priority to check the shared settings.")
      : paused() ? tr("New sessions use the machine default. The saved orders below are paused.")
      : tr("Select an agent to edit its order for this project.")}</p>
    <Show when={props.form}>
      <For each={agents}>{agent => {
        const scope = () => mode(policy(), props.id, agent);
        const chain = () => scope() === "inherit" ? policy().global[agent] : policy().projects[props.id]?.[agent];
        const entries = createMemo(() => catalog(accountsPage().accounts, agent));
        const active = () => scope() !== "off" && !paused() && props.form?.enabled && props.form.rules.session_limit &&
          (chain()?.order.filter(id => chain()?.allow_agent_change || provider(agent, id) === agent).length ?? 0) > 1;
        const changes = () => mixed(agent, chain()?.order ?? []);
        const order = createMemo(() => scope() !== "off" && chain()?.order.length
          ? orderText(chain()!.order, agent, entries()) : tr("Machine default"));
        return <button class="proj-priority-row" onClick={() => edit(agent)}>
          <span class="proj-agent"><AgentTile agent={agent} size={26} /><b>{agentLabel(agent)}</b></span>
          <span class="proj-order">
            <span class="catalog-actions">
              <b classList={{ "priority-ok": scope() === "custom" }}>{modeLabel(scope())}</b>
              <Show when={scope() !== "off" && chain()?.switch_on_limit}>
                <span class="muted">{active() ? tr("Switch on limit") : tr("Switch inactive")}</span>
              </Show>
              <Show when={scope() !== "off" && changes()}>
                <span class="priority-warn"><Icon name="triangle-alert" size={14} />{active() && chain()?.switch_on_limit && chain()?.allow_agent_change ? tr("Agent change") : tr("Agent change off")}</span>
              </Show>
            </span>
            <span class="muted proj-order-text" title={order()}>{order()}</span>
          </span>
          <Icon name="chevron-right" size={14} />
        </button>;
      }}</For>
    </Show>
  </section>;
}
