import { clearProviderFocus, focusedProvider, providerNotices } from "../../extensions/providerSessionGroups";
import { consoleKeys, consoleLabel, consolePage, consolePanel, type ConsolePage } from "../../extensions/providerConsole";
import { For, Show, batch, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import {
  activeProvider, initialProvider, localProviders, providerSelection, resultNoteNotice, sameInstallation,
  sessionDocumentNotice, sessionInterruptNotice,
} from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { Icon } from "../lib/icons";
import { ConsoleHeader } from "./ProviderConsole";
import { ProviderSurface } from "./ProviderSurface";
import { ProviderTools } from "./ProviderTools";
import { validProviderId, type Binding } from "./provider";

function Providers(props: { session?: string }) {
  const requested = () => props.session ? focusedProvider(selected()) : undefined;
  const keys = createMemo(() => props.session ? localProviders() : [...localProviders(), ...consoleKeys()]);
  const [manual, choose] = createSignal(props.session ? localProviders()[0] : initialProvider());
  const provider = createMemo(() => {
    const id = requested()?.provider ?? manual();
    return keys().includes(id) ? id : keys()[0];
  });
  createEffect(() => choose(provider()));
  const anonymous = props.session ? crypto.randomUUID().replaceAll("-", "") : null;
  // Keep the installation identity out of the guest-facing binding. A
  // generation change must retire the form even when its ID stays the same.
  type Target = { binding: Binding; installation?: ReturnType<typeof activeProvider>; console?: ConsolePage };
  const target = createMemo<Target | undefined>(previous => {
    const id = provider();
    if (!id) return;
    const item = consolePage(id);
    if (item && anonymous === null)
      return { console: item, binding: { provider: item.id, surface: "page", selection: null } };
    if (!validProviderId(id)) return;
    const installation = activeProvider(id);
    if (anonymous === null) return { installation, binding: { provider: id, surface: "page", selection: null } };
    if (props.session !== providerSelection(selected())) return;
    const selection = requested()?.member.selection ?? anonymous;
    // Hiding the window withdraws group membership. Retire the member view
    // immediately but wait until visible to load its anonymous replacement.
    if (pageHidden() && (previous?.binding.provider !== id || previous.binding.selection !== selection ||
        !sameInstallation(previous.installation, installation))) return;
    return { installation, binding: { provider: id, surface: "tab", selection } };
  }, undefined, { equals: (a, b) => a?.console === b?.console && a?.binding.provider === b?.binding.provider &&
    a?.binding.selection === b?.binding.selection && sameInstallation(a?.installation, b?.installation) });
  function pick(id: string) {
    if (id === provider() || !keys().includes(id)) return;
    batch(() => {
      if (props.session) clearProviderFocus();
      const item = consolePage(id);
      if (item) consolePanel()?.choose(item);
      choose(id);
    });
  }
  const name = (id: string) => {
    const item = consolePage(id);
    return item ? consoleLabel(item) : validProviderId(id) ? id : "";
  };
  const label = (id: string) => activeProvider(id)?.name ?? name(id);
  const duplicate = (id: string) => keys().some(other => other !== id && label(other) === label(id));
  const sources = createMemo(() => props.session ? [] :
    keys().filter(id => providerNotices(id)?.length));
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
        <Show when={target()?.console && consolePanel()} keyed fallback={<>
          <p>{!activeProvider(provider())
            ? tr("Only use providers you trust. Providers with session access can change live sessions.")
            : activeProvider(provider())?.session
              ? tr("This provider can direct agents with your account permissions. Disable it in Extensions to end access.")
              : tr("This provider can use its own files and what you enter here. It cannot read your conversations or use the network.")}</p>
          <Show when={activeProvider(provider())?.session?.resultTextBytes}>{bytes => <p>{resultNoteNotice(bytes())}</p>}</Show>
          <Show when={activeProvider(provider())?.session?.documentBytes}>{bytes => <p>{sessionDocumentNotice(bytes())}</p>}</Show>
          <Show when={activeProvider(provider())?.session?.interrupt}><p>{sessionInterruptNotice()}</p></Show>
        </>}>{active => <ConsoleHeader active={active} tr={tr} />}</Show>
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
                  <Show when={label(id) !== name(id)}><small dir="ltr">{name(id)}</small></Show>
                </div>
                <button type="button" class="btn" aria-label={tr("Open %1", name(id))}
                  onClick={() => open(id)}>{tr("Open")}</button>
              </header>
              <ul><For each={providerNotices(id)}>{item => <li><bdi>{item}</bdi></li>}</For></ul>
            </section>
          }</For>
        </details>
      </Show>
      <div class="provider-picker" role="group" aria-label={tr("Provider")}>
        <For each={keys()}>{id => {
          onCleanup(() => choices.delete(id));
          return <button ref={node => { choices.set(id, node); }} type="button" class="btn"
            aria-pressed={provider() === id} title={name(id)} onClick={() => pick(id)}>
            <bdi>{label(id)}</bdi>
            <Show when={duplicate(id)}><small dir="ltr">{name(id)}</small></Show>
          </button>;
        }}</For>
      </div>
      <Show when={target()} keyed>{item =>
        <ProviderSurface binding={item.binding} current={() => target() === item} pageChannel={item.console?.channel}
          follow={item.installation?.session || item.console ? () => !pageHidden() : undefined}
          hostControls={refresh => item.binding.surface === "page" && item.installation?.session &&
            <ProviderTools installation={item.installation} current={() => target() === item} refresh={refresh} />}
          tr={tr} refreshIcon={<Icon name="refresh-cw" size={14} />} />
      }</Show>
    </div>
  </section>;
}

export function ProviderPage() {
  return <Show when={localProviders().length || consolePanel()}><Providers /></Show>;
}

export function ProviderTab() {
  return <Show when={providerSelection(selected())} keyed>{session => <Providers session={session} />}</Show>;
}
