import { Show, createEffect, createSignal, on, onCleanup, onMount, type JSX } from "solid-js";
import { ProviderView, type Translate } from "./ProviderView";
import { providerOperations, readView, type Binding } from "./provider";

// The host keys this component by provider and selection. Recheck that
// binding before accepting an action or displaying an asynchronous response.
export function ProviderSurface(props: {
  binding: Binding;
  current: () => boolean;
  tr: Translate;
  refreshIcon?: JSX.Element;
}) {
  const tr = props.tr;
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
      {props.refreshIcon}{tr("Refresh")}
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
      <ProviderView tr={tr} view={item.view} busy={reading() || operation.blocked()} command={(id, value) => {
        if (current() && !reading() && snapshot() === item)
          operation.command({ ...binding, token: item.token }, id, value);
      }} />
    }</Show>
  </>;
}
