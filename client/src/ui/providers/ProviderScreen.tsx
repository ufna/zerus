import { For, Show, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { localProviders, providerSelection } from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { Icon } from "../lib/icons";
import { ProviderView } from "./ProviderView";
import { providerOperations, readView, type Binding } from "./provider";

function Surface(props: { binding: Binding; current: () => boolean }) {
  const binding = props.binding;
  const operation = providerOperations(binding.provider);
  const [snapshot, setSnapshot] = createSignal<Awaited<ReturnType<typeof readView>>>();
  const [reading, setReading] = createSignal(false);
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const current = () => mounted && props.current();
  const busy = () => reading() || operation.busy();
  const status = () => operation.last()?.status;
  async function read() {
    if (!current() || busy()) return;
    setReading(true);
    setSnapshot(undefined);
    const previous = operation.last();
    const result = await readView(binding);
    if (!current()) return;
    // Never resurrect a command from a read that predates a newer operation.
    if (previous !== operation.last()) {
      setReading(false);
      if (status() === "applied") void read();
      return;
    }
    if (result?.unresolved) operation.restore({ provider: binding.provider, ...result.unresolved });
    setSnapshot(result);
    setReading(false);
  }
  onMount(() => void read());
  createEffect(on(status, state => { if (state === "applied") void read(); }, { defer: true }));
  const warning = () => {
    switch (status()) {
      case "stale": return tr("The view changed. Refresh to see the latest actions.");
      case "refused": return tr("The provider refused this action. Refresh to see the latest actions.");
      case "unknown": return tr("The last action has an unknown outcome. Check its status without repeating it.");
    }
  };
  return <>
    <button class="btn provider-refresh" type="button" disabled={busy()} onClick={() => {
      if (!current() || busy()) return;
      operation.refresh();
      void read();
    }}>
      <Icon name="refresh-cw" size={14} />{tr("Refresh")}
    </button>
    <Show when={warning()}>{message => <div role="alert" class="provider-notice">
      {message()}
      <Show when={status() === "unknown"}>
        <button type="button" class="btn" disabled={busy()} onClick={() => {
          if (current() && !busy()) operation.check();
        }}>{tr("Check outcome")}</button>
      </Show>
    </div>}</Show>
    <Show when={snapshot()} keyed fallback={
      <p class="provider-read" role="status">{busy() ? tr("Loading…") : !warning() && tr("Could not load this provider view.")}</p>
    }>{item =>
      <ProviderView view={item.view} busy={reading() || operation.blocked()} command={(id, value) => {
        if (current() && !reading() && snapshot() === item)
          operation.command({ ...binding, token: item.token }, id, value);
      }} />
    }</Show>
  </>;
}

function Providers(props: { session?: string }) {
  const [provider, choose] = createSignal(localProviders()[0]);
  const target = props.session
    ? { surface: "tab", selection: crypto.randomUUID().replaceAll("-", "") } as const
    : { surface: "page", selection: null } as const;
  const active = () => localProviders().includes(provider()) && (!props.session || props.session === providerSelection(selected()));
  return <section class="provider-screen">
    <div class="provider-panel">
      <header>
        <h2>{tr("Local providers")}</h2>
        <p>{tr("Developer preview. Actions use test data and never contact live agents.")}</p>
      </header>
      <div class="provider-picker" role="group" aria-label={tr("Provider")}>
        <For each={localProviders()}>{id =>
          <button type="button" class="btn" aria-pressed={provider() === id} onClick={() => choose(id)}>
            <bdi>{id}</bdi>
          </button>
        }</For>
      </div>
      <Show when={active() && provider()} keyed>{id =>
        <Surface binding={{ ...target, provider: id }} current={() => active() && provider() === id} />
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
