import { clearProviderFocus, focusedProvider } from "../../extensions/providerSessionGroups";
import { For, Show, batch, createEffect, createMemo, createSignal } from "solid-js";
import { localProviders, providerSelection } from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { Icon } from "../lib/icons";
import { ProviderSurface } from "./ProviderSurface";
import type { Binding } from "./provider";

function Providers(props: { session?: string }) {
  const requested = () => props.session ? focusedProvider(selected()) : undefined;
  const [manual, choose] = createSignal(requested()?.provider ?? localProviders()[0]);
  const provider = () => requested()?.provider ?? manual();
  createEffect(() => { const id = requested()?.provider; if (id) choose(id); });
  const anonymous = props.session ? crypto.randomUUID().replaceAll("-", "") : null;
  const binding = createMemo<Binding | undefined>(previous => {
    const id = provider();
    if (!localProviders().includes(id)) return;
    if (anonymous === null) return { provider: id, surface: "page", selection: null };
    if (props.session !== providerSelection(selected())) return;
    const selection = requested()?.member.selection ?? anonymous;
    // Hiding the window withdraws group membership. Retire the member view
    // immediately but wait until visible to load its anonymous replacement.
    if (pageHidden() && (previous?.provider !== id || previous.selection !== selection)) return;
    return { provider: id, surface: "tab", selection };
  }, undefined, { equals: (a, b) => a?.provider === b?.provider && a?.selection === b?.selection });
  function pick(id: string) {
    if (id === provider()) return;
    batch(() => {
      if (props.session) clearProviderFocus();
      choose(id);
    });
  }
  return <section class="provider-screen">
    <div class="provider-panel">
      <header>
        <h2>{tr("Local providers")}</h2>
        <p>{tr("Developer preview. Changes can affect live sessions if you granted this provider access.")}</p>
      </header>
      <div class="provider-picker" role="group" aria-label={tr("Provider")}>
        <For each={localProviders()}>{id =>
          <button type="button" class="btn" aria-pressed={provider() === id} onClick={() => pick(id)}>
            <bdi>{id}</bdi>
          </button>
        }</For>
      </div>
      <Show when={binding()} keyed>{target =>
        <ProviderSurface binding={target} current={() => binding() === target}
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
