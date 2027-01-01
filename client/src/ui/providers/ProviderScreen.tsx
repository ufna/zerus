import { clearProviderFocus, focusedProvider, providerNotices } from "../../extensions/providerSessionGroups";
import { For, Show, batch, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import {
  activeProvider, initialProvider, localProviders, providerSelection, resultNoteNotice, sameInstallation,
} from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { Icon } from "../lib/icons";
import { ProviderSurface } from "./ProviderSurface";
import type { Binding } from "./provider";

function Providers(props: { session?: string }) {
  const requested = () => props.session ? focusedProvider(selected()) : undefined;
  const [manual, choose] = createSignal(props.session ? localProviders()[0] : initialProvider());
  const provider = createMemo(() => {
    const id = requested()?.provider ?? manual();
    return localProviders().includes(id) ? id : localProviders()[0];
  });
  createEffect(() => choose(provider()));
  const anonymous = props.session ? crypto.randomUUID().replaceAll("-", "") : null;
  // Keep the installation identity out of the guest-facing binding. A
  // generation change must retire the form even when its ID stays the same.
  type Target = { binding: Binding; installation: ReturnType<typeof activeProvider> };
  const target = createMemo<Target | undefined>(previous => {
    const id = provider();
    if (!id) return;
    const installation = activeProvider(id);
    if (anonymous === null) return { installation, binding: { provider: id, surface: "page", selection: null } };
    if (props.session !== providerSelection(selected())) return;
    const selection = requested()?.member.selection ?? anonymous;
    // Hiding the window withdraws group membership. Retire the member view
    // immediately but wait until visible to load its anonymous replacement.
    if (pageHidden() && (previous?.binding.provider !== id || previous.binding.selection !== selection ||
        !sameInstallation(previous.installation, installation))) return;
    return { installation, binding: { provider: id, surface: "tab", selection } };
  }, undefined, { equals: (a, b) => a?.binding.provider === b?.binding.provider &&
    a?.binding.selection === b?.binding.selection && sameInstallation(a?.installation, b?.installation) });
  function pick(id: string) {
    if (id === provider()) return;
    batch(() => {
      if (props.session) clearProviderFocus();
      choose(id);
    });
  }
  const label = (id: string) => activeProvider(id)?.name ?? id;
  const duplicate = (id: string) => localProviders().some(other => other !== id && label(other) === label(id));
  const sources = createMemo(() => props.session ? [] :
    localProviders().filter(id => providerNotices(id)?.length));
  const count = () => sources().reduce((n, id) => n + (providerNotices(id)?.length ?? 0), 0);
  let summary: HTMLDetailsElement | undefined;
  const choices = new Map<string, HTMLButtonElement>();
  function open(id: string) {
    if (!sources().includes(id)) return;
    pick(id);
    if (summary) summary.open = false;
    choices.get(id)?.focus();
  }
  return <section class="provider-screen">
    <div class="provider-panel">
      <header>
        <h2>{tr("Local providers")}</h2>
        <p>{!activeProvider(provider())
          ? tr("Only use providers you trust. Providers with session access can change live sessions.")
          : activeProvider(provider())?.session
            ? tr("This provider can direct agents with your account permissions. Disable it in Extensions to end access.")
            : tr("This provider can use its own files and what you enter here. It cannot read your conversations or use the network.")}</p>
        <Show when={activeProvider(provider())?.session?.resultTextBytes}>{bytes => <p>{resultNoteNotice(bytes())}</p>}</Show>
      </header>
      <Show when={count() > 0}>
        <details ref={summary} class="provider-bulletin">
          <summary>
            <Icon name="chevron-down" size={14} />
            {tr("Needs attention")} <strong>{count()}</strong>
          </summary>
          <For each={sources()}>{id =>
            <section>
              <header>
                <div>
                  <strong><bdi>{label(id)}</bdi></strong>
                  <Show when={label(id) !== id}><small dir="ltr">{id}</small></Show>
                </div>
                <button type="button" class="btn" aria-label={tr("Open %1", id)}
                  onClick={() => open(id)}>{tr("Open")}</button>
              </header>
              <ul><For each={providerNotices(id)}>{item => <li><bdi>{item}</bdi></li>}</For></ul>
            </section>
          }</For>
        </details>
      </Show>
      <div class="provider-picker" role="group" aria-label={tr("Provider")}>
        <For each={localProviders()}>{id => {
          onCleanup(() => choices.delete(id));
          return <button ref={node => { choices.set(id, node); }} type="button" class="btn"
            aria-pressed={provider() === id} title={id} onClick={() => pick(id)}>
            <bdi>{label(id)}</bdi>
            <Show when={duplicate(id)}><small dir="ltr">{id}</small></Show>
          </button>;
        }}</For>
      </div>
      <Show when={target()} keyed>{item =>
        <ProviderSurface binding={item.binding} current={() => target() === item}
          follow={item.installation?.session ? () => !pageHidden() : undefined}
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
