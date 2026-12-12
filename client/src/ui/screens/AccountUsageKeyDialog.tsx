import { TextInput } from "../lib/TextField";
import { Show, createSignal, onMount, onCleanup } from "solid-js";
import { Icon } from "../lib/icons";
import type { UsageKeyPrompt } from "../../store/accountUsageKeys";
import type { UsageKeyValues } from "../../bridge";
import { tr } from "../../i18n";

/** The key form of AccountSetupDialog's API-key variant, for the Z.ai Coding
 * Plan key of one computer. Add and Replace take an optional name and the key,
 * which is never shown back; Remove asks first, and only its own button removes.
 * The key form's rows are AccountSetupDialog's by ruling D2-P36: a change to
 * them is made in both dialogs. */
export default function AccountUsageKeyDialog(props: { prompt: UsageKeyPrompt; busy: boolean; applied: () => boolean; close(handle: string): void; confirm(values: UsageKeyValues, handle: string): void }) {
  const view = props.prompt, remove = view.action === "remove";
  const [name, setName] = createSignal(view.label), [key, setKey] = createSignal("");
  let dialog!: HTMLDialogElement, keyInput: HTMLInputElement | undefined;
  // The first focus is the key field, or Cancel for a removal.
  onMount(() => {
    dialog.showModal();
    queueMicrotask(() => dialog.querySelector<HTMLElement>("[data-initial]")?.focus());
  });
  /** Empties the key field and its signal: a typed key must not stay in a field the dialog leaves behind. */
  const forgetKey = () => { if (keyInput) keyInput.value = ""; setKey(""); };
  onCleanup(() => {
    forgetKey();
    dialog.close();
    const origin = view.origin.isConnected ? view.origin : undefined;
    if (!origin || ((view.action === "add" || remove) && props.applied())) {
      const row = document.querySelector<HTMLElement>(".acct-sub-row[aria-current='true']");
      (row ?? origin)?.focus();
    } else {
      origin.focus();
    }
  });
  const submit = (event: Event) => {
    event.preventDefault();
    // A removal has nothing to submit; only its Remove key button removes.
    if (remove) { props.close(view.handle); return; }
    if (props.busy || !key().trim()) return;
    props.confirm({ label: name().trim(), api_key: key().trim() }, view.handle);
    forgetKey();
  };
  return <dialog ref={dialog} class="dlg" style={{ width: "460px" }} aria-labelledby="accounts-usage-key-title"
    onCancel={(event) => { event.preventDefault(); if (!props.busy) props.close(view.handle); }} onClose={() => props.close(view.handle)}>
    <form onSubmit={submit}>
      <div class="dlg-head"><Icon name={remove ? "triangle-alert" : "key-round"} size={18} class="accent" />
        <h2 id="accounts-usage-key-title">{remove ? tr("Remove the Z.ai Coding Plan key on %1", view.machine) : tr("Z.ai Coding Plan key on %1", view.machine)}</h2><span class="grow" />
        <button type="button" class="icon-btn" aria-label={tr("Close")} disabled={props.busy} onClick={() => props.close(view.handle)}><Icon name="x" size={16} /></button>
      </div>
      <div class="dlg-body"><Show when={remove} fallback={<>
        <p>{tr("Sessions that use the Z.ai Coding Plan show its limits. The key stays on this computer and is not given to any agent.")}</p>
        <div class="form-row"><label for="ak-name">{tr("Name (optional)")}</label>
          <TextInput id="ak-name" class="field" maxLength={160} disabled={props.busy} value={name()} onInput={(event) => setName(event.currentTarget.value)} /></div>
        <div class="form-row"><label for="ak-key">{tr("API key")}</label>
          <TextInput ref={keyInput} data-initial id="ak-key" class="field" type="password" maxLength={4096} autocomplete="off" disabled={props.busy} value={key()} onInput={(event) => setKey(event.currentTarget.value)} /></div>
      </>}>
        <div class="confirm-body">
          <p><b>{tr("Remove the saved key from %1?", view.machine)}</b></p>
          <p class="muted" style={{ "white-space": "pre-line" }}>{tr("Sessions that use the Z.ai Coding Plan on %1 show no limits until a key is saved again.\n\nOpenCode and other tools keep their own keys. Zerus only forgets the copy it saved.", view.machine)}</p>
        </div>
      </Show></div>
      <div class="dlg-foot"><span class="spacer" />
        <Show when={remove} fallback={<>
          <button type="button" class="btn" disabled={props.busy} onClick={() => props.close(view.handle)}>{tr("Cancel")}</button>
          <button type="submit" class="btn primary" disabled={!key().trim() || props.busy}>{props.busy ? tr("Saving on %1…", view.machine) : tr("Save on %1", view.machine)}</button>
        </>}>
          <button type="button" class="btn solid-danger" disabled={props.busy} onClick={() => props.confirm({}, view.handle)}>{tr("Remove key")}</button>
          <button type="button" class="btn primary" data-initial autofocus disabled={props.busy} onClick={() => props.close(view.handle)}>{tr("Cancel")}</button>
        </Show>
      </div>
    </form>
  </dialog>;
}
