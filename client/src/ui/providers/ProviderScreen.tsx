import { clearProviderFocus, focusedProvider } from "../../extensions/providerSessionGroups";
import { For, Show, createEffect, createSignal } from "solid-js";
import { localProviders, providerSelection } from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { Icon } from "../lib/icons";
import { ProviderSurface } from "./ProviderSurface";

function Providers(props: { session?: string }) {
  const requested = () => props.session ? focusedProvider(selected()) : undefined;
  const [provider, choose] = createSignal(requested() ?? localProviders()[0]);
  createEffect(() => { const id = requested(); if (id) choose(id); });
  const target = props.session
    ? { surface: "tab", selection: crypto.randomUUID().replaceAll("-", "") } as const
    : { surface: "page", selection: null } as const;
  const active = () => localProviders().includes(provider()) && (!props.session || props.session === providerSelection(selected()));
  return <section class="provider-screen">
    <div class="provider-panel">
      <header>
        <h2>{tr("Local providers")}</h2>
        <p>{tr("Developer preview. Changes can affect live sessions if you granted this provider access.")}</p>
      </header>
      <div class="provider-picker" role="group" aria-label={tr("Provider")}>
        <For each={localProviders()}>{id =>
          <button type="button" class="btn" aria-pressed={provider() === id} onClick={() => { if (props.session) clearProviderFocus(); choose(id); }}>
            <bdi>{id}</bdi>
          </button>
        }</For>
      </div>
      <Show when={active() && provider()} keyed>{id =>
        <ProviderSurface binding={{ ...target, provider: id }} current={() => active() && provider() === id}
          tr={tr} refreshIcon={<Icon name="refresh-cw" size={14} />} />
      }</Show>
    </div>
  </section>;
}

export function ProviderPage() {
  return <Show when={localProviders().length}><Providers /></Show>;
}

export function ProviderTab() {
  return <Show when={providerSelection(selected())} keyed>{session => <Providers session={session} />}</Show>;
}
