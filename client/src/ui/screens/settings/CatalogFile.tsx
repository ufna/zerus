import { For, Show, createContext, createEffect, createMemo, createSignal, onCleanup, useContext } from "solid-js";
import {
  MAX_CATALOG_BYTES, readCatalogFile, withdrawalMatches, withdrawalState, type CatalogEdition, type CatalogFile, type Withdrawal,
} from "../../../extensions/catalogFile";
import { packages, validPublisherKey, type PackagePreview } from "../../../extensions/packages";
import { tr } from "../../../i18n";
import { Icon } from "../../lib/icons";
import { TextArea, TextInput } from "../../lib/TextField";

// Keep advisories visible during local review, scoped to this open file.
export const CatalogWithdrawals = createContext<() => readonly Withdrawal[] | undefined>();

export function WithdrawalNote(props: { item: PackagePreview; rollback?: boolean; publisherKey?: string; publisherSequence?: number }) {
  const entries = useContext(CatalogWithdrawals);
  return <Show when={entries?.()?.some(ref => withdrawalMatches(ref, props.item, props.publisherKey, props.publisherSequence))}>
    <span class="ec-warning">{props.rollback
      ? tr("The open catalog marks rollback copy %1 as withdrawn.", props.item.manifest.version)
      : tr("The open catalog marks version %1 as withdrawn.", props.item.manifest.version)}</span>
  </Show>;
}

// One deadline per open file, including while its advisories are visible
// outside the catalog tab. Recheck after sleep or a wall-clock change.
export function useCatalogFile() {
  const [file, setFile] = createSignal<CatalogFile>();
  const [expired, setExpired] = createSignal(false);
  createEffect(() => {
    const edition = file()?.edition;
    if (!edition) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    function check() {
      clearTimeout(timer);
      if (!edition || file()?.edition !== edition) return;
      const now = Date.now();
      const left = edition.expiresAt * 1000 - now;
      if (left <= 0 || now < edition.issuedAt * 1000) {
        setExpired(true);
        setFile(undefined);
        return;
      }
      timer = setTimeout(check, Math.min(left, 2_147_483_647));
    }
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    onCleanup(() => {
      clearTimeout(timer);
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    });
    check();
  });
  return { file, expired, open(next?: CatalogFile) { setExpired(false); setFile(next); } };
}

export function PublisherKey(props: { value: string; next?: boolean }) {
  return <div class="ec-key">
    <span>{props.next ? tr("New publisher public key") : tr("Publisher public key")}</span>
    <code dir="ltr">{props.value}</code>
  </div>;
}

export function EditionDetails(props: { edition: CatalogEdition }) {
  const date = (seconds: number) => new Date(seconds * 1000).toLocaleString();
  return <>
    <div class="ec-contents">
      <strong class="chip tabular">{tr("Edition %1", props.edition.sequence)}</strong>
      <span>{tr("Issued %1", date(props.edition.issuedAt))}</span>
      <span>{tr("Expires %1", date(props.edition.expiresAt))}</span>
    </div>
    <Show when={props.edition.nextKey}>{key => <div class="ec-handover">
      <PublisherKey value={key()} next />
      <p>{tr("Both keys signed this edition. Verify the new key separately. Updating switches this package to the new key, even if you roll back.")}</p>
    </div>}</Show>
  </>;
}

export function CatalogFilePicker(props: { open(file: CatalogFile): void; claimReview(): () => boolean }) {
  const [draft, setDraft] = createSignal<string>();
  const [key, setKey] = createSignal<string>();
  const [busy, setBusy] = createSignal(false);
  const [failed, setFailed] = createSignal<boolean | "expired">(false);
  const signed = () => key() !== undefined;
  const blocked = () => busy() || (signed() && !validPublisherKey(key()));
  const saved = createMemo(() => packages.snapshot()?.packages.filter(item => item.publisherKey) ?? []);
  let input!: HTMLInputElement;
  let alive = true;
  onCleanup(() => { alive = false; });

  async function review(source: Blob | string) {
    if (blocked() || !alive) return;
    const publicKey = key();
    const current = props.claimReview();
    setBusy(true);
    setFailed(false);
    try {
      if (typeof source !== "string" && source.size > MAX_CATALOG_BYTES) throw new Error();
      const text = typeof source === "string" ? source
        : new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await source.arrayBuffer());
      if (!alive || !current()) return;
      const file = await readCatalogFile(text, publicKey);
      if (alive && current() && key() === publicKey) props.open(file);
    } catch (reason) {
      if (alive && current()) setFailed(reason === "expired" ? "expired" : true);
    } finally { if (alive) setBusy(false); }
  }

  return <div class="ec-picker">
    <div class="ec-contents">
      <input ref={input} hidden type="file" accept=".json,application/json" disabled={blocked()}
        onChange={event => {
          const picked = event.currentTarget.files?.[0];
          event.currentTarget.value = "";
          if (picked) void review(picked);
        }} />
      <button type="button" class="btn small" disabled={blocked()} onClick={() => input.click()}>
        <Icon name="file-text" size={15} />{tr("Open catalog file…")}
      </button>
      <button type="button" class="btn small" disabled={busy()} aria-expanded={draft() !== undefined}
        onClick={() => { setFailed(false); setDraft(draft() === undefined ? "" : undefined); }}>
        {draft() === undefined ? tr("Paste catalog JSON…") : tr("Cancel")}
      </button>
      <button type="button" class="btn small ec-signed" disabled={busy()} aria-pressed={signed()}
        onClick={() => { setFailed(false); setKey(signed() ? undefined : ""); }}>
        {tr("Signed catalog")}
      </button>
      <Show when={busy()}><span role="status">{tr("Checking…")}</span></Show>
    </div>
    <Show when={signed()}>
      <div class="ec-publisher">
        <strong>{tr("Publisher public key")}</strong>
        <p>{tr("Get the Ed25519 public key from a trusted source separate from the catalog. Paste 64 lowercase hexadecimal characters.")}</p>
        <TextInput class="field mono" type="text" aria-label={tr("Publisher public key")} dir="ltr"
          autocomplete="off" spellcheck={false} disabled={busy()} value={key()}
          aria-invalid={!!key() && !validPublisherKey(key())}
          onInput={event => {
            setFailed(false);
            const field = event.currentTarget;
            if (field.value.length > 128) field.value = "";
            setKey(field.value.trim());
          }} />
        <Show when={saved().length}>
          <div class="ec-contents">
            {tr("Reuse the key saved for")}
            <For each={saved()}>{item =>
              <button type="button" class="btn small" data-publisher-package={item.manifest.id}
                disabled={busy()} onClick={() => { setFailed(false); setKey(item.publisherKey); }}>
                <bdi dir="ltr">{item.manifest.id}</bdi>
              </button>
            }</For>
          </div>
        </Show>
      </div>
    </Show>
    <Show when={draft() !== undefined}>
      <TextArea class="field mono" aria-label={tr("Catalog JSON")} spellcheck={false} disabled={busy()}
        value={draft()} onInput={event => {
          const field = event.currentTarget;
          const oversized = field.value.length > MAX_CATALOG_BYTES;
          if (oversized) field.value = "";
          setFailed(oversized);
          setDraft(field.value);
        }} />
      <button type="button" class="btn small primary" disabled={blocked() || !draft()?.trim()}
        onClick={() => void review(draft()!)}>{tr("Review catalog")}</button>
    </Show>
    <Show when={failed()}><p role="alert">{failed() === "expired"
      ? tr("This catalog has expired or is not valid yet. Check the computer clock or ask for a current edition.") : signed()
      ? tr("Could not verify the signed catalog. Check the public key and file. No packages were changed.")
      : <>{tr("Could not verify this catalog. Choose a valid UTF-8 catalog file up to 256 KiB.")}{" "}
        {tr("For a signed file, select Signed catalog and enter the public key first.")}</>}</p></Show>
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
