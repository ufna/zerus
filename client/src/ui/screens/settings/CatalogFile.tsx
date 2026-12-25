import { For, Show, createContext, createMemo, createSignal, onCleanup, useContext } from "solid-js";
import {
  MAX_CATALOG_BYTES, readCatalogFile, withdrawalMatches, withdrawalState, type CatalogFile, type Withdrawal,
} from "../../../extensions/catalogFile";
import { packages, type PackagePreview } from "../../../extensions/packages";
import { tr } from "../../../i18n";
import { Icon } from "../../lib/icons";
import { TextArea } from "../../lib/TextField";

// Keep advisories visible during local review, scoped to this open file.
export const CatalogWithdrawals = createContext<() => readonly Withdrawal[] | undefined>();

export function WithdrawalNote(props: { item: PackagePreview; rollback?: boolean }) {
  const entries = useContext(CatalogWithdrawals);
  return <Show when={entries?.()?.some(ref => withdrawalMatches(ref, props.item))}>
    <span class="ec-warning">{props.rollback
      ? tr("The open catalog marks rollback copy %1 as withdrawn.", props.item.manifest.version)
      : tr("The open catalog marks version %1 as withdrawn.", props.item.manifest.version)}</span>
  </Show>;
}

export function CatalogFilePicker(props: { open(file: CatalogFile): void; claimReview(): () => boolean }) {
  const [draft, setDraft] = createSignal<string>();
  const [busy, setBusy] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  let input!: HTMLInputElement;
  let alive = true;
  onCleanup(() => { alive = false; });

  async function review(source: Blob | string) {
    if (busy() || !alive) return;
    const current = props.claimReview();
    setBusy(true);
    setFailed(false);
    try {
      if (typeof source !== "string" && source.size > MAX_CATALOG_BYTES) throw new Error();
      const text = typeof source === "string" ? source
        : new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await source.arrayBuffer());
      if (!alive || !current()) return;
      const file = await readCatalogFile(text);
      if (alive && current()) props.open(file);
    } catch {
      if (alive && current()) setFailed(true);
    } finally { if (alive) setBusy(false); }
  }

  return <div class="ec-picker">
    <div class="ec-contents">
      <input ref={input} hidden type="file" accept=".json,application/json" disabled={busy()}
        onChange={event => {
          const picked = event.currentTarget.files?.[0];
          event.currentTarget.value = "";
          if (picked) void review(picked);
        }} />
      <button type="button" class="btn small" disabled={busy()} onClick={() => input.click()}>
        <Icon name="file-text" size={15} />{tr("Open catalog file…")}
      </button>
      <button type="button" class="btn small" disabled={busy()} aria-expanded={draft() !== undefined}
        onClick={() => { setFailed(false); setDraft(draft() === undefined ? "" : undefined); }}>
        {draft() === undefined ? tr("Paste catalog JSON…") : tr("Cancel")}
      </button>
      <Show when={busy()}><span role="status">{tr("Checking…")}</span></Show>
    </div>
    <Show when={draft() !== undefined}>
      <TextArea class="field mono" aria-label={tr("Catalog JSON")} spellcheck={false} disabled={busy()}
        value={draft()} onInput={event => {
          const field = event.currentTarget;
          const oversized = field.value.length > MAX_CATALOG_BYTES;
          if (oversized) field.value = "";
          setFailed(oversized);
          setDraft(field.value);
        }} />
      <button type="button" class="btn small primary" disabled={busy() || !draft()?.trim()}
        onClick={() => void review(draft()!)}>{tr("Review catalog")}</button>
    </Show>
    <Show when={failed()}><p role="alert">{tr("Could not verify this catalog. Choose a valid UTF-8 catalog file up to 256 KiB.")}</p></Show>
  </div>;
}

export function WithdrawalList(props: { entries: readonly Withdrawal[]; manage(id: string): void }) {
  return <div class="ec-withdrawals">
    <strong>{tr("Withdrawn versions (%1)", props.entries.length)}</strong>
    <p>{tr("These notices apply only to this file. Check the source before disabling, removing or rolling back a package.")}</p>
    <For each={props.entries}>{entry => {
      const state = createMemo(() => withdrawalState(entry, packages.snapshot()));
      const label = () => {
        switch (state()) {
          case "current": return tr("Installed version");
          case "previous": return tr("Rollback copy");
          case "absent": return tr("No exact local match");
          case "unknown": return tr("Package list unavailable");
        }
      };
      return <div class="ec-contents" data-match={state()}>
        <details class="ec-details">
          <summary><bdi dir="ltr">{entry.id} {entry.version}</bdi></summary>
          <code dir="ltr">SHA-256 {entry.digest}</code>
        </details>
        <span role="status">{label()}</span>
        <Show when={state() === "current" || state() === "previous"}>
          <button type="button" class="btn small" onClick={() => props.manage(entry.id)}>{tr("Manage")}</button>
        </Show>
      </div>;
    }}</For>
  </div>;
}
