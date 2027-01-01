import { For, Show, createEffect, createSignal, createUniqueId, on, onCleanup, onMount } from "solid-js";
import type { InstalledProvider } from "../../extensions/localProviders";
import {
  providerTools, toolTextLimit, validToolValue, watchToolReceipt, type ToolAction, type ToolHistory, type ToolValues,
} from "../../extensions/providerTools";
import { activeProvider } from "../../extensions/providerWorkspace";
import { tr } from "../../i18n";
import { Icon } from "../lib/icons";
import { TextInput } from "../lib/TextField";
import { ProviderToolReceipt } from "./ProviderToolReceipt";

type Props = { installation: InstalledProvider; current: () => boolean; refresh: () => void };

// The registry refresh at expiry can still be in flight when a queued click
// arrives. Withdraw the form at the deadline and check the clock on dispatch.
export function ProviderTools(props: Props) {
  const live = () => activeProvider(props.installation.id);
  const tool = providerTools(props.installation);
  const history = watchToolReceipt(props.installation, () => tool.pending() === "run");
  const [now, tick] = createSignal(Date.now());
  const active = (time = Date.now()) => {
    const item = live();
    return props.current() && !!item?.enabled && item.session?.phase === "active" &&
      (item.session.expires ?? 0) * 1000 > time;
  };
  createEffect(() => {
    const deadline = (live()?.session?.expires ?? 0) * 1000;
    if (deadline <= now()) return;
    const timer = setTimeout(() => tick(Date.now()), Math.min(2_147_483_647, Math.max(0, deadline - Date.now())));
    onCleanup(() => clearTimeout(timer));
  });
  return <Show when={active(now())} fallback={<ProviderToolReceipt history={history} />}>
    <ToolPanel tool={tool} current={active} refresh={props.refresh} history={history} />
  </Show>;
}

function ToolPanel(props: {
  tool: ReturnType<typeof providerTools>; current: () => boolean; refresh: () => void; history: ToolHistory;
}) {
  const tool = props.tool;
  const { connection, pending, result, issue } = tool;
  const heading = createUniqueId(), trust = createUniqueId(), picker = createUniqueId(), label = createUniqueId();
  const controls = createUniqueId();
  const [expanded, setExpanded] = createSignal(pending() === "connect");
  const connected = () => {
    const item = connection();
    return item?.status === "connected" ? item : undefined;
  };
  const collapsed = () => !!connected() && !expanded();
  const summary = () => {
    const saved = props.history.record();
    return collapsed() && !props.history.failed() && saved?.status === "done" ? saved : undefined;
  };
  const [action, select] = createSignal<ToolAction>();
  let panel!: HTMLElement;
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const current = () => mounted && props.current();
  const ready = () => current() && !pending();
  const blocked = () => collapsed() || !!pending() || props.history.pending();
  async function activate(request: () => Promise<void> | undefined) {
    if (!ready()) return;
    const focused = panel.contains(document.activeElement);
    await request();
    // Disabling or replacing the initiating control can strand keyboard
    // focus on the document. Leave a deliberate focus change alone.
    if (focused && ready() && document.activeElement === document.body) {
      const target = (!collapsed() && panel.querySelector("select")) || panel.querySelector("button");
      target?.focus();
    }
  }
  onMount(() => { if (current()) void tool.info(); });
  createEffect(on(connection, () => select(undefined)));
  createEffect(on(result, reply => {
    if (current() && (reply?.status === "done" || reply?.status === "unknown")) {
      select(undefined);
      props.refresh();
    }
  }, { defer: true }));
  const waiting = () => {
    switch (pending()) {
      case "info": return tr("Checking tool connection…");
      case "connect": return tr("Choose SHA256SUMS and review the trust dialog.");
      case "disconnect": return tr("Confirm disconnection in the desktop dialog.");
      case "reset": return tr("Review the saved connection in the desktop dialog.");
      case "run": return tr("Follow the desktop prompts, then wait for the tool to finish.");
    }
  };
  const problem = () => {
    switch (issue()) {
      case "busy": return tr("The tool is busy. Wait for the current operation to finish.");
      case "stale": return tr("The provider or kit changed. Check the connection before continuing.");
      case "invalid": return tr("Zerus could not verify the kit or the supplied values.");
      case "store": return tr("The action did not start. Zerus could not access the tool records.");
      case "unavailable": return tr("Companion tools are unavailable. Check that the provider is enabled.");
      case "unknown": return tr("Zerus could not confirm the tool connection.");
    }
  };
  const outcome = () => {
    const last = result(), saved = props.history.record();
    if (last && saved && last.kit === saved.kit && last.operation === saved.operation && last.status === saved.status) {
      if (last.message === saved.message) return;
      if (saved.status === "unknown" && last.message ===
          tr("The earlier action may still have taken effect. Check its original result before trying again.")) return;
    }
    switch (last?.status) {
      case "done": return tr("Done");
      case "cancelled": return tr("Cancelled");
      case "refused": return tr("The tool refused this action.");
      case "unknown": return tr("The outcome is unknown. Check the result before repeating this action.");
    }
  };
  const Heading = () => <strong id={heading}><Icon name="plug" size={15} />{tr("Companion tools")}</strong>;
  return <section ref={panel} class="provider-tools" aria-labelledby={heading}>
    <Show when={connected()} keyed>{item =>
      <button type="button" class="provider-tool-toggle" aria-expanded={expanded()} aria-controls={controls}
        onClick={() => setExpanded(open => !open)}>
        <Heading />
        <Show when={collapsed()}><bdi>{item.label}</bdi></Show>
        <Show when={summary()}>{saved =>
          <span><bdi>{saved().label}</bdi> <strong>{tr("Done")}</strong></span>
        }</Show>
        <Icon name="chevron-down" size={16} />
      </button>
    }</Show>
    <div id={controls} class="provider-tool-panel" hidden={collapsed()}>
      <div class="provider-connect">
        <div>
          <Show when={!connected()}><Heading /></Show>
          <p id={trust}>{tr("Only connect kits you trust. Their code runs with your computer account permissions.")}</p>
          <Show when={connection()?.status === "disconnected"}>
            <p id={picker}>{tr("Select SHA256SUMS in the extracted kit")}</p>
          </Show>
          <Show when={connection()?.status === "changed"}>
            <p role="alert" id={label}>{tr("The kit moved or changed. Disconnect it, then connect it again.")}</p>
          </Show>
          <Show when={connection()?.status === "damaged"}>
            <p role="alert" id={label}>{tr("The saved connection is damaged. Forget it to connect a kit again.")}</p>
          </Show>
        </div>
        <Show when={connection()} keyed fallback={
          <Show when={!pending()}><button type="button" class="btn" onClick={() => {
            if (!connection()) { setExpanded(true); void activate(tool.info); }
          }}>{tr("Check connection")}</button></Show>
        }>{item => item.status === "disconnected"
          ? <button type="button" class="btn" aria-describedby={trust + " " + picker}
              disabled={!!pending()} onClick={() => {
                setExpanded(true);
                void activate(() => tool.connect(item));
              }}>{tr("Connect kit…")}</button>
          : item.status === "damaged"
          ? <button type="button" class="btn" disabled={!!pending()} aria-describedby={label}
              onClick={() => void activate(() => tool.reset(item))}>{tr("Forget connection…")}</button>
          : <button type="button" class="btn small" disabled={collapsed() || !!pending()} aria-describedby={label}
              onClick={() => void activate(() => tool.disconnect(item))}>{tr("Disconnect")}</button>
        }</Show>
      </div>
      <Show when={connected()} keyed>{item =>
        <div class="provider-tool-actions">
          <label>
            <bdi id={label}>{item.label}</bdi>
            <select class="field" aria-label={tr("Tool action")} aria-describedby={label}
              disabled={blocked()} value={action()?.id ?? ""}
              onChange={event => {
                const id = event.currentTarget.value;
                if (!blocked() && current() && connection() === item) select(item.actions.find(option => option.id === id));
              }}>
              <option value="">{tr("Choose an action…")}</option>
              <For each={item.actions}>{option =>
                <option value={option.id} dir="auto">{option.label}</option>
              }</For>
            </select>
          </label>
          <Show when={action()} keyed>{operation =>
            <ToolForm action={operation} busy={blocked()} trust={trust} submit={values => {
              if (!blocked() && action() === operation) void activate(() => tool.run(item, operation, values));
            }} />
          }</Show>
        </div>
      }</Show>
    </div>
    <Show when={waiting()}>{message => <div role="status">{message()}</div>}</Show>
    <Show when={problem()}>{message => <div role="alert">{message()}</div>}</Show>
    <Show when={outcome()}>{message =>
      <div role={result()?.status === "unknown" || result()?.status === "refused" ? "alert" : "status"}>
        <strong>{message()}</strong>
        <Show when={result()?.message}>{value => <bdi>{value()}</bdi>}</Show>
      </div>
    }</Show>
    <Show when={!summary()}><ProviderToolReceipt history={props.history} /></Show>
  </section>;
}

function ToolForm(props: { action: ToolAction; busy: boolean; trust: string; submit: (values: ToolValues) => void }) {
  const { action } = props;
  const description = createUniqueId();
  const [values, setValues] = createSignal<ToolValues>(Object.fromEntries(action.fields.map(field => [
    field.id, field.kind === "text" || field.kind === "choice" ? "" : field.kind !== "toggle" && !field.optional,
  ])));
  const ready = () => !props.busy && action.fields.every(field => validToolValue(field, values()[field.id]));
  let mounted = true;
  onCleanup(() => { mounted = false; });
  return <form aria-label={action.label} aria-describedby={description} onSubmit={event => {
    event.preventDefault();
    if (mounted && ready()) props.submit(values());
  }}>
    <p id={description}><bdi>{action.description}</bdi></p>
    <Show when={action.fields.length}>
      <div class="provider-tool-fields">
        <For each={action.fields}>{field => {
          const value = () => values()[field.id];
          const set = (next: string | boolean) => {
            if (mounted && !props.busy) setValues(old => ({ ...old, [field.id]: next }));
          };
          if (field.kind === "text") {
            const error = createUniqueId();
            const invalid = () => !!value() && !validToolValue(field, value());
            return <div>
              <label>
                <span><bdi>{field.label}</bdi>{field.optional && <small>{tr("Optional")}</small>}</span>
                {/* HTML measures UTF-16. Keep an overflow character so pasting cannot silently submit a prefix. */}
                <TextInput class="field" type="text" autocomplete="off" maxlength={toolTextLimit * 2 + 1}
                  disabled={props.busy} required={!field.optional}
                  aria-invalid={invalid()} aria-describedby={invalid() ? error : undefined}
                  value={String(value())} onInput={event => set(event.currentTarget.value)} />
              </label>
              <Show when={invalid()}>
                <small id={error} role="alert">
                  {tr("Use up to %1 characters without leading or trailing spaces or formatting controls.", toolTextLimit)}
                </small>
              </Show>
            </div>;
          }
          if (field.kind === "choice") return <label>
            <bdi>{field.label}</bdi>
            <select class="field" required disabled={props.busy} value={String(value())}
              onChange={event => set(event.currentTarget.value)}>
              <option value="">—</option>
              <For each={field.choices}>{choice => <option dir="auto" value={choice}>{choice}</option>}</For>
            </select>
          </label>;
          const path = field.kind === "folder" ? tr("Choose a folder during review") :
            field.kind === "file" ? tr("Choose a file during review") : undefined;
          if (path && !field.optional) return <div class="provider-tool-path">
            <Icon name={field.kind === "folder" ? "folder" : "file-text"} size={15} />
            <span><bdi>{field.label}</bdi><small>{path}</small></span>
          </div>;
          return <label class="check">
            <input type="checkbox" checked={value() === true} disabled={props.busy}
              onChange={event => set(event.currentTarget.checked)} />
            <span><bdi>{field.label}</bdi>{path && <small>{path}</small>}</span>
          </label>;
        }}</For>
      </div>
    </Show>
    <button class="btn primary" type="submit" disabled={!ready()} aria-describedby={description + " " + props.trust}>
      {tr("Review action…")}
    </button>
  </form>;
}
