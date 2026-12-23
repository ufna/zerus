import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "../../../bridge";
import { tr } from "../../../i18n";
import { accountsPage, loadAccounts } from "../../../store/accounts";
import type { RecoveryForm } from "../../../store/maintenance";
import { Icon } from "../../lib/icons";
import { agentLabel } from "../../sessions/switch-ui";
import { agents, catalog, editPriority, emptyPriority, mixed, mode, modeLabel, orderText, provider } from "./priority";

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
    void loadAccounts().catch(() => {});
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
  const policy = () => props.form?.account_priority ?? emptyPriority;
  const paused = () => policy().paused || policy().paused_projects?.includes(props.id);
  return <section class="catalog-box proj-priority">
    <div class="catalog-actions">
      <strong class="grow">{tr("Account priority")}</strong>
      <Show when={paused()}><span class="priority-warn">{policy().paused ? tr("Paused globally") : tr("Priority paused")}</span></Show>
      <button class="btn small" onClick={() => editPriority(props.id, "codex")}>{tr("Configure")}</button>
    </div>
    <Show when={props.form} fallback={<span class="muted">{tr("Waiting for account settings")}</span>}>
      <For each={agents}>{agent => {
        const scope = () => mode(policy(), props.id, agent);
        const chain = () => scope() === "inherit" ? policy().global[agent] : policy().projects[props.id]?.[agent];
        const entries = createMemo(() => catalog(accountsPage().accounts, agent));
        const active = () => scope() !== "off" && !paused() && props.form?.enabled && props.form.rules.session_limit &&
          (chain()?.order.filter(id => chain()?.allow_agent_change || provider(agent, id) === agent).length ?? 0) > 1;
        const changes = () => mixed(agent, chain()?.order ?? []);
        return <button class="proj-priority-row" onClick={() => editPriority(props.id, agent)}>
          <b>{agentLabel(agent)}</b><span>{modeLabel(scope())}</span>
          <span class="grow ell" title={orderText(chain()?.order ?? [], agent, entries())}>
            {scope() !== "off" && chain()?.order.length ? orderText(chain()!.order, agent, entries()) : tr("Machine default")}
          </span>
          <Show when={scope() !== "off" && chain()?.switch_on_limit}>
            <span class="muted">{active() ? tr("Switch on limit") : tr("Switch inactive")}</span>
          </Show>
          <Show when={scope() !== "off" && changes()}>
            <span class="priority-warn"><Icon name="triangle-alert" size={14} />{active() && chain()?.allow_agent_change ? tr("Agent change") : tr("Agent change off")}</span>
          </Show>
          <Icon name="chevron-right" size={14} />
        </button>;
      }}</For>
    </Show>
  </section>;
}
