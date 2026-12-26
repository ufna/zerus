import exampleCatalog from "../../../extensions/examples/catalogs/kiln.json?raw";
import { For, Show, createContext, createEffect, createMemo, createSignal, onCleanup, useContext } from "solid-js";
import {
  MAX_CATALOG_BYTES, forgetRepository, previewRecovery, readCatalogFile, readReleaseCatalog, readRepositoryCatalog, recoverRepository,
  rememberRepository, repositoryStatus, validReplacement, withdrawalMatches, withdrawalState,
  type CatalogEdition, type CatalogFile, type RepositoryRecovery, type SavedRepository, type Withdrawal,
} from "../../../extensions/catalogFile";
import { packages, validPublisherKey, type PackagePreview, type CatalogProof } from "../../../extensions/packages";
import { packageNotice } from "../../../extensions/packageNotices";
import { tr } from "../../../i18n";
import { platform } from "../../../store/shortcuts";
import { Icon } from "../../lib/icons";
import { TextArea, TextInput } from "../../lib/TextField";

// Preview notices are scoped to this file. Remembered notices come only
// from a verified write and follow their exact local copy across restarts.
export const CatalogWithdrawals = createContext<() => readonly Withdrawal[] | undefined>();

function savedNotice(item: PackagePreview) {
  return packages.snapshot()?.packages.find(p => p.manifest.id === item.manifest.id)
    ?.advisories?.find(n => n.digest === item.digest);
}

export function useWithdrawalCheck() {
  const entries = useContext(CatalogWithdrawals);
  return (item: PackagePreview, key?: string, sequence?: number) =>
    !!savedNotice(item) || !!entries?.()?.some(ref => withdrawalMatches(ref, item, key, sequence));
}

export function WithdrawalNote(props: { item: PackagePreview; rollback?: boolean; publisherKey?: string; publisherSequence?: number }) {
  const entries = useContext(CatalogWithdrawals);
  return <Show when={savedNotice(props.item)} fallback={
    <Show when={entries?.()?.some(ref => withdrawalMatches(ref, props.item, props.publisherKey, props.publisherSequence))}>
      <span class="ec-warning">{props.rollback
        ? tr("The open catalog marks rollback copy %1 as withdrawn.", props.item.manifest.version)
        : tr("The open catalog marks version %1 as withdrawn.", props.item.manifest.version)}</span>
    </Show>
  }>{notice => <span class="ec-warning">{props.rollback
    ? tr("The publisher withdrew rollback copy %1 in edition %2.", props.item.manifest.version, notice().sequence)
    : tr("The publisher withdrew version %1 in edition %2.", props.item.manifest.version, notice().sequence)}</span>}</Show>;
}

type RepositoryState = {
  pending?: "status" | "preview" | "recovery" | "write";
  saved?: SavedRepository | null;
  error?: string;
  changed?: boolean;
  recovery?: { preview?: RepositoryRecovery; error?: string };
};

export function useCatalogFile(claimReview: () => () => boolean) {
  const [file, setFile] = createSignal<CatalogFile>();
  const [expired, setExpired] = createSignal(false);
  const [repository, setRepository] = createSignal<RepositoryState>();
  onCleanup(() => setRepository(undefined));
  function open(next?: CatalogFile) {
    setExpired(false);
    setFile(next);
    setRepository(undefined);
  }
  function panel(state: RepositoryState) {
    setRepository(state);
    setExpired(false);
    setFile(undefined);
  }
  function cancelRepository() {
    // Let an explicit write finish across tab changes. Never replay it.
    if (repository()?.pending !== "write") setRepository(undefined);
  }
  async function showRepository(error?: string) {
    if (repository()?.pending) return;
    claimReview();
    if (error) return panel({ error, saved: reviewedSource() });
    const request = { pending: "status" } as const;
    panel(request);
    try {
      const saved = await repositoryStatus();
      if (repository() === request) panel({ saved });
    } catch (reason) {
      if (repository() === request) panel({ error: repositoryError(reason) });
    }
  }
  function reviewedSource(): SavedRepository | null | undefined {
    const shown = file();
    if (!shown?.repository || !shown.edition) return repository()?.saved;
    return shown.repositoryProof.repositorySaved
      ? { source: shown.repositoryProof.repositorySource, lastAccepted: shown.edition.sequence, revision: shown.repositoryRevision }
      : null;
  }
  async function checkRepository() {
    const saved = reviewedSource();
    if (repository()?.pending || repository()?.recovery || saved === undefined) return;
    const ticket = claimReview();
    const request = { pending: "preview", saved } as const;
    const current = () => repository() === request && ticket();
    // Drop offers and withdrawal notices before a refresh. A cancelled
    // check must not replace a later file, even after reopening the panel.
    panel(request);
    try {
      const verified = await readRepositoryCatalog(current);
      const proof = verified.repositoryProof;
      if (!proof || proof.repositorySaved !== !!saved || (saved && (saved.source !== proof.repositorySource ||
          !verified.edition || verified.edition.sequence < saved.lastAccepted))) throw "changed";
      if (current()) open(verified);
    } catch (reason) {
      if (!current()) return;
      // A refused download may have committed verified metadata, including
      // revocation of this same edition. Read the local checkpoint once
      // before offering a new Forget. Never retry the network operation.
      if (saved && ["metadata", "publisher", "delegation", "download", "limits", "expired"].includes(String(reason))) {
        try {
          const latest = await repositoryStatus();
          if (current()) panel({ saved: latest, error: repositoryError(reason) });
        } catch (statusError) {
          if (current()) panel({ error: repositoryError(statusError) });
        }
      } else panel({ saved, error: repositoryError(reason), changed: reason === "changed" && !!saved });
    } finally {
      if (repository() === request) panel({ saved });
    }
  }
  async function write(change: () => Promise<SavedRepository | null>) {
    claimReview();
    const request = { pending: "write" } as const;
    panel(request);
    try {
      const saved = await change();
      if (repository() === request) panel({ saved });
    } catch (reason) {
      // The write may have completed. Require a fresh local status before
      // offering further changes, including another Forget.
      if (repository() === request) panel({ error: repositoryError(reason) });
    }
  }
  function remember(reviewed: CatalogFile) {
    if (reviewed === file() && reviewed.repository && !reviewed.repositoryProof.repositorySaved)
      return write(() => rememberRepository(reviewed));
  }
  function forget(reviewed: SavedRepository) {
    if (reviewed === repository()?.saved && !repository()?.pending && !repository()?.recovery)
      return write(async () => { await forgetRepository(reviewed); return null; });
  }
  function beginRecovery(saved: SavedRepository) {
    const state = repository();
    if (state?.saved !== saved || !state.changed || state.pending || state.recovery) return;
    claimReview();
    panel({ ...state, recovery: {} });
  }
  function cancelRecovery() {
    const state = repository();
    if (state?.recovery) panel({ ...state, recovery: undefined, pending: undefined });
  }
  async function checkReplacement(replacement: string) {
    const state = repository();
    if (!state?.saved || !state.recovery || state.pending || state.recovery.preview ||
        !validReplacement(state.saved, replacement)) return;
    const ticket = claimReview();
    const request = { ...state, pending: "recovery", recovery: {} } as const;
    panel(request);
    try {
      const preview = await previewRecovery(state.saved, replacement);
      if (repository() === request && ticket()) panel({ ...state, recovery: { preview } });
    } catch (reason) {
      if (repository() === request && ticket()) panel({ ...state, recovery: {
        error: reason === "changed" ? tr("Check the new fingerprint and use a later edition than the saved one.")
          : repositoryError(reason),
      } });
    } finally {
      if (repository() === request) panel({ ...state, recovery: {} });
    }
  }
  function recover(reviewed: RepositoryRecovery) {
    const state = repository();
    if (!state?.saved || state.recovery?.preview !== reviewed || state.pending) return;
    const saved = state.saved;
    return write(() => recoverRepository(saved, reviewed));
  }
  // One deadline per open file, including while its advisories are visible
  // outside the catalog tab. Recheck after sleep or a wall-clock change.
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
  return {
    file, expired, open, repository, showRepository, checkRepository, cancelRepository, remember, forget,
    beginRecovery, cancelRecovery, checkReplacement, recover,
  };
}

function repositoryError(reason: unknown) {
  switch (reason) {
    case "metadata": return tr("Could not verify the repository metadata. Check the computer clock and the test server.");
    case "publisher": return tr("Could not verify the publisher or the signed catalog.");
    case "limits": return tr("The repository exceeded a download limit.");
    case "delegation": return tr("The repository no longer authorizes this catalog.");
    case "download": return tr("The catalog download failed verification.");
    case "storage": return tr("Could not read or save the local repository state.");
    case "busy": return tr("Another repository check is in progress. Try again shortly.");
    case "changed": return tr("The repository source changed. Check the server and reopen the test repository panel.");
    case "expired": return tr("This catalog has expired or is not valid yet. Check the computer clock or ask for a current edition.");
    default: return tr("The local test server is unavailable. Check that it is running.");
  }
}

export function RepositoryNotice() {
  return <>
    <p>{tr("Zerus will check the repository again before saving this package. If the catalog changes, review it again.")}</p>
    <p>{tr("Installed packages stay on this computer when the test server stops.")}</p>
  </>;
}

export function SourceFingerprint(props: { value: string; saved: boolean }) {
  return <div class="ec-key">
    <Show when={props.saved}><strong class="ec-on">{tr("Saved source")} </strong></Show>
    <span>{tr("Source fingerprint")}</span>
    <code dir="ltr">{props.value}</code>
  </div>;
}

export function RepositorySource(props: {
  file: CatalogFile; remember(file: CatalogFile): void; claimReview(): () => boolean;
}) {
  const [confirm, setConfirm] = createSignal(false);
  return <Show when={props.file.repositoryProof} keyed>{proof =>
    <div class="ec-source">
      <SourceFingerprint value={proof.repositorySource} saved={proof.repositorySaved} />
      <Show when={!proof.repositorySaved}>
        <Show when={confirm()} fallback={
          <button type="button" class="btn small" onClick={() => { props.claimReview(); setConfirm(true); }}>
            {tr("Remember source…")}
          </button>
        }>
          <p>{tr("Compare the full fingerprint with the source printed by the server. Only continue if they match.")}</p>
          <p>{tr("Zerus will accept only this test source until you forget it.")}</p>
          <div class="ec-contents">
            <button type="button" class="btn small primary" onClick={() => props.remember(props.file)}>{tr("Remember source")}</button>
            <button type="button" class="btn small" onClick={() => setConfirm(false)}>{tr("Cancel")}</button>
          </div>
        </Show>
      </Show>
    </div>
  }</Show>;
}

function RecoveryForm(props: { source: ReturnType<typeof useCatalogFile>; saved: SavedRepository }) {
  const [replacement, setReplacement] = createSignal("");
  const state = props.source.repository;
  const busy = () => !!state()?.pending;
  const valid = () => validReplacement(props.saved, replacement());
  return <div class="ec-recovery">
    <p class="ec-warning">{tr("Recover only if the original signing keys are lost.")}</p>
    <Show when={state()?.recovery?.preview} keyed fallback={
      <>
        <strong>{tr("New source fingerprint")}</strong>
        <p>{tr("Enter the full fingerprint from an independent, trusted source. Use 64 lowercase hexadecimal characters.")}</p>
        <TextInput class="field mono" type="text" aria-label={tr("New source fingerprint")} dir="ltr"
          autocomplete="off" spellcheck={false} disabled={busy()} value={replacement()}
          aria-invalid={!!replacement() && !valid()}
          onInput={event => {
            const field = event.currentTarget;
            if (field.value.length > 128) field.value = "";
            setReplacement(field.value);
          }} />
        <Show when={state()?.recovery?.error}>{error => <p role="alert">{error()}</p>}</Show>
        <div class="ec-contents">
          <button type="button" class="btn small primary" disabled={busy() || !valid()}
            onClick={() => void props.source.checkReplacement(replacement())}>
            {busy() ? tr("Checking repository…") : tr("Check replacement")}
          </button>
          <button type="button" class="btn small" onClick={props.source.cancelRecovery}>{tr("Cancel")}</button>
        </div>
      </>
    }>{review =>
      <>
        <div class="ec-key">
          <span>{tr("New source fingerprint")}</span>
          <code dir="ltr">{review.source}</code>
        </div>
        <strong>{tr("Edition %1", review.lastAccepted)}</strong>
        <PublisherKey value={review.publicKey} next />
        <div class="ec-key"><span>SHA-256</span><code dir="ltr">{review.digest}</code></div>
        <p class="ec-warning">{tr("Recovery changes repository trust only. Installed packages stay bound to the previous publisher. A different publisher cannot update them.")}</p>
        <div class="ec-contents">
          <button type="button" class="btn small danger" onClick={() => void props.source.recover(review)}>
            {tr("Replace saved source")}
          </button>
          <button type="button" class="btn small" onClick={props.source.cancelRecovery}>{tr("Cancel")}</button>
        </div>
      </>
    }</Show>
  </div>;
}

export function RepositoryPanel(props: { source: ReturnType<typeof useCatalogFile> }) {
  const state = props.source.repository;
  const [forget, setForget] = createSignal<SavedRepository>();
  return <section class="ec-repository ec-publisher" aria-label={tr("Local test repository")}>
    <h4>{tr("Local test repository")}</h4>
    <Show when={state()?.pending !== "write" && state()?.saved} keyed>{saved =>
      <div class="ec-source">
        <SourceFingerprint value={saved.source} saved />
        <strong>{tr("Last accepted edition %1", saved.lastAccepted)}</strong>
        <Show when={forget() === saved} fallback={
          <Show when={state()?.recovery} fallback={
            <div class="ec-contents">
              <button type="button" class="btn small" disabled={!!state()?.pending}
                onClick={() => setForget(saved)}>{tr("Forget source…")}</button>
              <Show when={state()?.changed}>
                <button type="button" class="btn small" onClick={() => props.source.beginRecovery(saved)}>
                  {tr("Recover source…")}
                </button>
              </Show>
            </div>
          }>
            <RecoveryForm source={props.source} saved={saved} />
          </Show>
        }>
          <p class="ec-warning">{tr("Forgetting clears this source and its local verification history. Installed packages stay on this computer.")}</p>
          <div class="ec-contents">
            <button type="button" class="btn small danger" onClick={() => {
              setForget(undefined);
              props.source.forget(saved);
            }}>{tr("Forget source")}</button>
            <button type="button" class="btn small" onClick={() => setForget(undefined)}>{tr("Cancel")}</button>
          </div>
        </Show>
      </div>
    }</Show>
    <details open={state()?.saved === null}>
      <summary>{tr("Test server commands")}</summary>
      <p>{tr("Developer preview. Start the test server on this computer from the Zerus source folder.")}</p>
      <p>{tr("Start with a new source on each run")}</p>
      <code dir="ltr">bash crates/extension-contract/repository-lab/run.sh serve</code>
      <p>{tr("Reuse the same source for 12 hours across restarts. Private keys are not saved.")}</p>
      <code dir="ltr">bash crates/extension-contract/repository-lab/run.sh serve-saved</code>
      <Show when={state()?.saved}>
        <p>{tr("Simulate a replacement source at edition 42")}</p>
        <code dir="ltr">bash crates/extension-contract/repository-lab/run.sh serve-recovery</code>
      </Show>
    </details>
    <Show when={!state()?.recovery && state()?.error}>{error => <p role="alert">{error()}</p>}</Show>
    <Show when={!forget() && !state()?.recovery}>
      <p>{tr("Zerus contacts only the local test server. Opening the catalog does not install packages.")}</p>
      <div class="ec-contents">
        <button class="btn small primary" type="button" disabled={!!state()?.pending || state()?.saved === undefined}
          onClick={() => void props.source.checkRepository()}>
          {state()?.pending === "write" ? tr("Saving…") : state()?.pending ? tr("Checking repository…") : tr("Open repository")}
        </button>
        <button class="btn small" type="button" disabled={state()?.pending === "write"}
          onClick={props.source.cancelRepository}>{tr("Cancel")}</button>
      </div>
    </Show>
  </section>;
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

export function CatalogFilePicker(props: { open(file: CatalogFile): void; claimReview(): () => boolean; testRepository(): void }) {
  const [draft, setDraft] = createSignal<string>();
  const [key, setKey] = createSignal<string>();
  const [busy, setBusy] = createSignal(false);
  const [failed, setFailed] = createSignal<boolean | "expired" | "github">(false);
  const signed = () => key() !== undefined;
  const examples = () => !signed() && draft() === undefined;
  const blocked = () => busy() || (signed() && !validPublisherKey(key()));
  const saved = createMemo(() => packages.snapshot()?.packages.filter(item => item.publisherKey) ?? []);
  let input!: HTMLInputElement;
  let alive = true;
  onCleanup(() => { alive = false; });

  async function review(source: Blob | string, example = false) {
    if (blocked() || !alive || (example && !examples())) return;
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
      if (alive && current() && key() === publicKey) props.open(example ? { ...file, example: true } : file);
    } catch (reason) {
      if (alive && current()) setFailed(reason === "expired" ? "expired" : true);
    } finally { if (alive) setBusy(false); }
  }

  async function openRelease() {
    if (!alive || blocked() || !examples()) return;
    const current = props.claimReview();
    setBusy(true);
    setFailed(false);
    try {
      const file = await readReleaseCatalog();
      if (alive && current() && examples()) props.open(file);
    } catch {
      if (alive && current()) setFailed("github");
    } finally { if (alive) setBusy(false); }
  }

  return <div class="ec-picker">
    <strong>{tr("Catalog from file")}</strong>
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
    <details class="ec-extras">
      <summary>{tr("Examples and developer tools")}</summary>
      <Show when={platform === "linux" || platform === "macos"}>
        <button type="button" class="btn small" disabled={busy()} onClick={props.testRepository}>
          {tr("Test repository…")}
        </button>
      </Show>
      <Show when={examples()}>
        <section class="ec-publisher ec-example" aria-label={tr("Zerus example catalog")}>
          <strong>{tr("Zerus example catalog")}</strong>
          <p>{tr("Both options open the same Batch Watch catalog. Open the bundled copy offline or choose Open from GitHub to contact GitHub once.")}</p>
          <div class="ec-contents">
            <button type="button" class="btn small" disabled={busy()} onClick={() => void review(exampleCatalog, true)}>
              {tr("Open example catalog")}
            </button>
            <button type="button" class="btn small" disabled={busy()} onClick={() => void openRelease()}>
              {tr("Open from GitHub")}
            </button>
          </div>
        </section>
      </Show>
    </details>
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
    <Show when={failed()}><p role="alert">{failed() === "github"
      ? tr("Could not download or verify the GitHub catalog. Check your connection or open the bundled example offline.") : failed() === "expired"
      ? tr("This catalog has expired or is not valid yet. Check the computer clock or ask for a current edition.") : signed()
      ? tr("Could not verify the signed catalog. Check the public key and file. No packages were changed.")
      : <>{tr("Could not verify this catalog. Choose a valid UTF-8 catalog file up to 256 KiB.")}{" "}
        {tr("For a signed file, select Signed catalog and enter the public key first.")}</>}</p></Show>
  </div>;
}

export function WithdrawalList(props: { entries: readonly Withdrawal[]; proof?: CatalogProof; manage(id: string): void; repositoryFailed(): void }) {
  const [failed, setFailed] = createSignal(false);
  async function remember(entry: Withdrawal) {
    const snapshot = packages.snapshot();
    const current = snapshot?.packages.find(p => p.manifest.id === entry.id);
    if (!snapshot || !current || !props.proof || packages.saving()) return;
    setFailed(false);
    try {
      const revision = await packages.change({ action: "remember", id: entry.id, digest: entry.digest,
        current: current.digest, revision: snapshot.revision, proof: props.proof });
      packageNotice("remember", entry.id, revision);
    } catch (reason) {
      if (reason === "repository" && props.proof.repository) props.repositoryFailed();
      else setFailed(true);
    }
  }
  return <div class="ec-withdrawals">
    <strong>{tr("Withdrawn versions (%1)", props.entries.length)}</strong>
    <p>{props.proof ? tr("Save a warning to see it offline. This does not disable the package. Earlier clients cannot open a package list with saved warnings.")
      : tr("Preview warnings close with this file. A signed update can save a warning for its rollback copy.")}</p>
    <Show when={failed()}><p role="alert">{tr("Could not confirm the saved warning. Check Local packages and reopen the catalog.")}</p></Show>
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
          <Show when={props.proof}>
            <Show when={!packages.snapshot()?.packages.find(p => p.manifest.id === entry.id)
              ?.advisories?.some(n => n.digest === entry.digest && n.sequence >= entry.edition!.sequence)}
              fallback={<span>{tr("Saved on this device")}</span>}>
              <button type="button" class="btn small" disabled={packages.saving()}
                onClick={() => void remember(entry)}>{tr("Save warning")}</button>
            </Show>
          </Show>
          <button type="button" class="btn small" onClick={() => props.manage(entry.id)}>{tr("Manage")}</button>
        </Show>
      </div>;
    }}</For>
  </div>;
}
