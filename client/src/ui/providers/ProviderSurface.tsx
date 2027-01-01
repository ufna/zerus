import { Show, createEffect, createSignal, on, onCleanup, onMount, type JSX } from "solid-js";
import { ProviderView, type Translate } from "./ProviderView";
import { providerOperations, type Binding, type ProviderChannel } from "./provider";

// The host keys this component by provider and selection. Recheck that
// binding before accepting an action or displaying an asynchronous response.
export function ProviderSurface(props: {
  binding: Binding;
  pageChannel?: ProviderChannel;
  current: () => boolean;
  follow?: () => boolean;
  tr: Translate;
  refreshIcon?: JSX.Element;
  hostControls?: (refresh: () => void) => JSX.Element;
}) {
  const tr = props.tr;
  const binding = props.binding;
  const operation = props.pageChannel ?? providerOperations(binding.provider);
  const [snapshot, setSnapshot] = createSignal<Awaited<ReturnType<typeof operation.read>>>();
  const [reading, setReading] = createSignal(false);
  const [refreshRequested, requestRefresh] = createSignal(false);
  let article: HTMLElement | undefined;
  // The binding owns only the inspected ID. Every snapshot gets a fresh
  // picker, draft and command ticket, even after a successful edit.
  let inspected: { title: string; id: string } | undefined;
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const current = () => mounted && props.current();
  const busy = () => reading() || operation.busy();
  const status = () => operation.last()?.status;
  function editing() {
    if (!article?.isConnected) return false;
    // A prefilled value alone must not stop updates. An emptied draft must.
    return article.contains(document.activeElement) ||
      !!article.querySelector(".provider-graph[data-editing], form[data-provider-dirty]");
  }
  async function read(background = false) {
    if (!current() || busy()) return;
    // Each successful read replaces the previous command ticket. Keep the
    // last board visible and serialize reads with all user submissions.
    if (background && (operation.blocked() || editing() || !props.follow?.())) return;
    setReading(true);
    if (!background) setSnapshot(undefined);
    const previous = operation.last();
    const result = await operation.read(binding);
    if (!current()) return;
    // Never resurrect a command from a read that predates a newer operation.
    if (previous !== operation.last()) {
      setReading(false);
      if (status() === "applied") void read();
      return;
    }
    // A page-only display cannot settle a tab ticket. Hold this view until
    // the original tab settles it and a fresh snapshot removes the hold.
    if (result?.unresolved && !(props.pageChannel && result.unresolved.surface === "tab"))
      operation.restore({ provider: binding.provider, ...result.unresolved });
    if (!background || result) {
      if (inspected && (result?.view.title !== inspected.title || !result.view.graphEdit ||
          !result.view.graph?.some(node => node.id === inspected?.id))) inspected = undefined;
      setSnapshot(result);
    }
    setReading(false);
  }
  onMount(() => {
    void read();
    if (!props.follow) return;
    const timer = setInterval(() => void read(true), 5_000);
    onCleanup(() => clearInterval(timer));
  });
  createEffect(on(status, state => { if (state === "applied") void read(); }, { defer: true }));
  // A host action can finish during a poll. Wait for that read, keep drafts
  // intact and never clear or retry a guest command to refresh the display.
  createEffect(() => {
    if (!refreshRequested() || busy()) return;
    requestRefresh(false);
    if (!editing()) void read();
  });
  const otherSurface = () => !!props.pageChannel && snapshot()?.unresolved?.surface === "tab";
  const warning = () => {
    if (otherSurface()) return tr("Check the previous action in the original session tab before continuing.");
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
    {props.hostControls?.(() => requestRefresh(true))}
    <Show when={warning()}>{message => <div role="alert" class="provider-notice">
      {message()}
      <Show when={status() === "unknown" && !otherSurface()}>
        <button type="button" class="btn" disabled={busy()} onClick={() => {
          if (current() && !busy()) operation.check();
        }}>{tr("Check outcome")}</button>
      </Show>
    </div>}</Show>
    <Show when={snapshot()} keyed fallback={
      <p class="provider-read" role="status">{busy() ? tr("Loading…") : !warning() && tr("Could not load this provider view.")}</p>
    }>{item =>
      <ProviderView tr={tr} view={item.view} article={element => { article = element; }}
        documentRecipient={binding.surface === "page"
          ? props.pageChannel ? tr("Console / %1", binding.provider) : binding.provider
          : undefined}
        current={() => current() && snapshot() === item}
        initialNode={inspected?.id} onInspect={id => {
          if (current() && snapshot() === item && item.view.graphEdit)
            inspected = { title: item.view.title, id };
        }}
        busy={reading() || operation.blocked() || otherSurface()} command={(id, value) => {
          const action = item.view.actions.find(action => action.id === id);
          if (action && current() && !reading() && !otherSurface() && snapshot() === item)
            operation.command({ ...binding, token: item.token }, action, value);
        }} />
    }</Show>
  </>;
}
