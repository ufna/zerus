import { For, Show } from "solid-js";
import { tr } from "../../i18n";
import type { AccountModelCatalog } from "../../bridge";
import type { AgentOptions } from "../../types";
import { Dropdown } from "../lib/Dropdown";

export function speedLabel(speed: string) {
  return speed === "fast" ? tr("Fast") : speed === "ultrafast" ? tr("Ultrafast") : tr("Standard");
}

export function SpeedField(props: {
  id: string; options: string[]; value: string; fallback?: string;
  disabled?: boolean; onChange(value: string): void;
}) {
  const choices = () => [
    ...(props.fallback ? [{ value: "", label: props.fallback }] : []),
    ...props.options.map(value => ({ value, label: speedLabel(value) })),
  ];
  return <Show when={props.options.length}>
    <div class="form-row">
      <label for={props.id}>{tr("Speed")}</label>
      <Dropdown id={props.id} class="field" data-keys="select" aria-label={tr("Speed")}
        disabled={props.disabled} value={props.value} onChange={props.onChange} options={choices()} />
    </div>
    <Show when={props.value === "fast" || props.value === "ultrafast"}>
      <div class="form-row"><span/><span class="hint">{tr("Faster responses use more of your usage allowance.")}</span></div>
    </Show>
  </Show>;
}

function description(flag: string) {
  switch (flag) {
    case "--search": return tr("Live web search");
    case "--no-alt-screen": return tr("Keep terminal scrollback");
    case "--no-daemon": return tr("Run without the Codex daemon");
    case "--strict-config": return tr("Reject unknown configuration keys");
    case "--verbose": return tr("Show verbose output");
    case "--no-chrome": return tr("Disable Chrome integration");
    case "--plan": return tr("Start in plan mode");
    default: return "";
  }
}

export function NativeArguments(props: {
  options?: string[]; selected: string[]; disabled?: boolean; onChange(values: string[]): void;
}) {
  return <Show when={props.options?.length}>
    <div class="form-row top">
      <span/>
      <details class="agent-options">
        <summary>{tr("Advanced")} <span class="muted">{tr("Native arguments")} ({props.selected.length})</span></summary>
        <For each={props.options}>{flag =>
          <label><input type="checkbox" data-keys="check" checked={props.selected.includes(flag)}
            disabled={props.disabled} onChange={e => props.onChange(props.options!.filter(v =>
              v === flag ? e.currentTarget.checked : props.selected.includes(v)))}/>
            <code>{flag}</code> <span class="muted">{description(flag)}</span></label>
        }</For>
      </details>
    </div>
  </Show>;
}

export function LaunchOptions(props: {
  agent: string; catalog: AccountModelCatalog; value: AgentOptions; disabled: boolean;
  onChange(next: AgentOptions): void;
}) {
  const defaults = () => props.catalog.defaults;
  const inherited = () => defaults().model || props.catalog.provider_defaults.model;
  const model = () => props.value.model || inherited();
  const selected = () => props.catalog.models.find(row => row.id === model());
  const effort = () => props.value.model ? props.value.effort : defaults().effort;
  const speed = () => props.value.model ? props.value.speed : defaults().speed ?? "";
  const args = () => defaults().native_arguments ?? [];
  const change = (patch: Partial<AgentOptions>) => props.onChange({ ...props.value, ...patch });
  return <>
    <Show when={props.agent === "codex" && props.catalog.models.length}>
      <div class="form-row">
        <label for="ns-codex-model">{tr("Model")}</label>
        <Dropdown id="ns-codex-model" class="field" data-keys="select" disabled={props.disabled}
          value={props.value.model} onChange={id => change({ model:id, effort:"", speed:"" })}
          options={[{ value:"", label: inherited() ? tr("Account default (%1)", inherited()) : tr("Account default") },
            ...props.catalog.models.map(row => ({ value: row.id, label: row.label }))]} />
      </div>
      <Show when={!selected() && props.catalog.models.some(row => row.speed_options?.length)}>
        <div class="form-row"><span/><span class="hint">{tr("Choose a model to see available speeds.")}</span></div>
      </Show>
      <Show when={selected()?.effort_options.length}>
        <div class="form-row"><label for="ns-codex-effort">{tr("Effort")}</label>
          <Dropdown id="ns-codex-effort" class="field" data-keys="select" disabled={props.disabled}
            value={effort()} onChange={v => change({ model:model(), effort:v, speed:speed() })}
            options={[{ value:"", label:tr("Provider default") }, ...(selected()?.effort_options ?? []).map(value => ({value, label:value}))]}/>
        </div>
      </Show>
      <SpeedField id="ns-speed" options={selected()?.speed_options ?? []} value={speed()}
        fallback={tr("Provider default")} disabled={props.disabled}
        onChange={v => change({ model:model(), effort:effort(), speed:v })}/>
    </Show>
    <NativeArguments options={props.catalog.native_argument_options} disabled={props.disabled}
      selected={props.value.native_arguments ?? args()}
      onChange={values => change({ native_arguments: JSON.stringify(values) === JSON.stringify(args()) ? undefined : values })} />
  </>;
}
