import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
import { catalogBlockReason, type CatalogFile, type CatalogFileEntry, type UnavailablePackage } from "../../../extensions/catalogFile";
import type { CatalogEntry, CatalogKit, CatalogPackage } from "../../../extensions/extensionCatalog";
import { readExtensionKit, type ExtensionKit } from "../../../extensions/extensionKits";
import { packages } from "../../../extensions/packages";
import { comparePackage, type ProfilePackage } from "../../../extensions/profilePackages";
import { tr } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Icon } from "../../lib/icons";
import {
  CatalogFilePicker, EditionDetails, PublisherKey, RepositoryNotice, RepositoryPanel, RepositorySource,
  WithdrawalList, type useCatalogFile,
} from "./CatalogFile";
import { CatalogPackageAction, PackageImport } from "./ExtensionPackages";
import { PackageCompatibility, mismatchLabel } from "./PackageCompatibility";
import { ExtensionProfiles } from "./ExtensionProfiles";
import { permissionLabel, statusLabel } from "./ProfilePackages";
import "../../styles/extension-catalog.css";

type ClaimReview = () => () => boolean;

function catalogTitle(file: CatalogFile) {
  if (file.release) return tr("GitHub example catalog");
  if (file.repository) return tr("Local test repository");
  return file.example ? tr("Example catalog") : tr("Catalog from file");
}

function icon(manifest: CatalogPackage["manifest"]) {
  const contribution = manifest.contributes[0];
  switch (contribution.query) {
    case "activity.groups/1": return "list-tree";
    case "activity.breakdown/1": return "activity";
    case "session.progress/1": return "list-todo";
    default: return manifest.contributes.some(c => c.slot === "sessions.view/1") ? "terminal" : "layout-dashboard";
  }
}

function Permissions(props: { references: readonly ProfilePackage[] }) {
  return <details class="ec-details">
    <summary>{tr("Permissions and fingerprints")}</summary>
    <For each={props.references}>{ref =>
      <div>
        <strong><bdi dir="ltr">{ref.id}</bdi> <span class="tabular">{ref.version}</span></strong>
        <ul><For each={ref.permissions}>{permission =>
          <li>{permissionLabel(permission)} <code dir="ltr">{permission}</code></li>
        }</For></ul>
        <code dir="ltr">SHA-256 {ref.digest}</code>
      </div>
    }</For>
  </details>;
}

function KitCard(props: { entry: CatalogKit; claimReview: ClaimReview }) {
  const entry = props.entry;
  const [kit, setKit] = createSignal<ExtensionKit>();
  const [checking, setChecking] = createSignal(false);
  const [error, setError] = createSignal("");
  const ready = createMemo(() => entry.references.filter(ref => comparePackage(ref, packages.snapshot()).status === "ready").length);
  const locked = () => checking() || !!kit() || packages.saving() || !packages.snapshot() || !settingsAvailable();
  let alive = true;
  onCleanup(() => { alive = false; });

  async function review() {
    if (!alive || locked()) return;
    const current = props.claimReview();
    setError("");
    setChecking(true);
    try {
      const result = await readExtensionKit(entry.text);
      if (!alive || !current()) return;
      if (!settingsAvailable() || !packages.snapshot()) throw new Error();
      // The kit review compares against the live snapshot. Each subsequent
      // package confirmation independently pins its own revision.
      setKit(result);
    } catch {
      if (alive && current()) setError(tr("Could not verify the catalog kit. Try again."));
    } finally { if (alive) setChecking(false); }
  }

  return <>
    <header>
      <span class="ec-mark"><Icon name="layers" size={20} /></span>
      <h4>{tr(entry.title)}</h4>
      <Show when={packages.snapshot()}>
        <span class="ec-state" classList={{ "ec-on": ready() === entry.references.length }} role="status">
          {tr("%1 of %2 ready", ready(), entry.references.length)}
        </span>
      </Show>
    </header>
    <p>{tr(entry.description)}</p>
    <div class="ec-contents">
      <For each={entry.references}>{ref => <span class="chip"><bdi dir="ltr">{ref.id}</bdi> {ref.version}</span>}</For>
    </div>
    <Permissions references={entry.references} />
    <Show when={packages.supported()}>
      <footer>
        <button type="button" class="btn small primary" disabled={locked()} onClick={() => void review()}>
          {checking() ? tr("Checking…") : tr("Review kit…")}
        </button>
        <Show when={error()}><p role="alert">{error()}</p></Show>
      </footer>
    </Show>
    <Show when={kit()} keyed>{verified =>
      <ExtensionProfiles initial={verified} close={() => setKit(undefined)} />
    }</Show>
  </>;
}

function PackageCard(props: {
  entry: CatalogPackage | CatalogFileEntry; claimReview: ClaimReview; manage(id: string): void; repositoryFailed?(error: string): void;
}) {
  const entry = props.entry;
  const bundled = "kind" in entry;
  const id = entry.reference.id;
  const comparison = createMemo(() => comparePackage(entry.reference, packages.snapshot()));
  const conflict = () => packages.snapshot() && catalogBlockReason(entry, comparison().installed);
  const label = () => {
    if (conflict() === "handover") return tr("Update only");
    if (conflict() === "sequence") return tr("Newer edition required");
    if (conflict() === "key") return tr("Different publisher key");
    const state = comparison();
    if (state.status === "missing") return tr("Available");
    if (state.status === "ready") return tr("Enabled");
    if (state.status === "disabled") return tr("Installed, disabled");
    return statusLabel(state);
  };

  return <>
    <header>
      <span class="ec-mark"><Icon name={icon(bundled ? entry.manifest : entry.item.manifest)} size={19} /></span>
      <h4>{bundled ? tr(entry.title) : <bdi dir="ltr">{id}</bdi>}</h4>
      <Show when={packages.snapshot()}>
        <span class="ec-state" data-status={conflict() ? "different" : comparison().status}
          classList={{ "ec-on": !conflict() && comparison().status === "ready" }} role="status">{label()}</span>
      </Show>
    </header>
    <div class="ec-contents">
      {bundled && <bdi dir="ltr">{id}</bdi>}
      <span class="chip tabular">{entry.reference.version}</span>
    </div>
    <p>{bundled ? tr(entry.description) : entry.reference.permissions.map(permissionLabel).join(", ")}</p>
    <Permissions references={[entry.reference]} />
    <Show when={conflict()}>
      <p class="ec-warning">{conflict() === "handover"
        ? tr("A key change requires an installed package. Ask the publisher for a regular edition for a first install.")
        : conflict() === "sequence"
          ? tr("Use a signed edition higher than %1.", comparison().installed!.publisherSequence!)
          : tr("This offer cannot replace the installed package. Check the original source in Local packages.")}</p>
    </Show>
    <Show when={packages.supported()}>
      <footer>
        <CatalogPackageAction entry={entry} claimReview={props.claimReview} repositoryFailed={props.repositoryFailed} />
        <Show when={comparison().installed}>
          <button type="button" class="btn small" onClick={() => props.manage(id)}>{tr("Manage")}</button>
        </Show>
      </footer>
    </Show>
  </>;
}

export function ExtensionCatalog(props: {
  entries: readonly CatalogEntry[]; showImport: boolean; manage(id: string): void; claimReview: ClaimReview;
  source: ReturnType<typeof useCatalogFile>; listings: readonly CatalogFileEntry[]; unavailable: readonly UnavailablePackage[];
}) {
  const [importing, setImporting] = createSignal(false);
  const source = props.source;
  onCleanup(source.cancelRepository);
  return <section class="extension-catalog" aria-label={tr("Extension catalog")}>
    <h3>{tr("Extension catalog")}</h3>
    <Show when={packages.supported()}><PackageCompatibility /></Show>
    <Show when={!packages.supported()}><p>{tr("Open the desktop app to manage local packages.")}</p></Show>
    <Show when={packages.supported() && packages.failed()}>
      <div class="ec-contents" role="alert">{tr("Package list unavailable")}
        <button type="button" class="btn small" onClick={() => void packages.refresh()}>{tr("Retry")}</button>
      </div>
    </Show>
    <Show when={source.file()} keyed fallback={
      <Show when={source.repository()} fallback={
        <Show when={props.showImport && packages.supported()}>
          <CatalogFilePicker open={source.open} claimReview={props.claimReview} testRepository={() => source.showRepository()} />
        </Show>
      }>
        <RepositoryPanel source={source} />
      </Show>
    }>{file =>
      <section class="ec-file" aria-label={catalogTitle(file)}>
        <header class="ec-contents">
          <Icon name="file-text" size={17} />
          <h4>{catalogTitle(file)} <bdi dir="ltr">{file.namespace}</bdi></h4>
          <span>{tr("Packages in file (%1)", file.packages.length + (file.unavailable?.length ?? 0))}</span>
          <Show when={file.repository}>
            <button type="button" class="btn small" onClick={() => void source.checkRepository()}>
              {tr("Refresh repository")}
            </button>
          </Show>
          <button type="button" class="btn small" onClick={() => { props.claimReview(); source.open(); }}>
            {tr("Close catalog")}
          </button>
        </header>
        <Show when={file.example || file.release}>
          <p>{tr("Batch Watch counts successful and failed tool calls separately and shows plan progress. This unsigned example comes with Zerus. Installing it adds a real package on this computer.")}</p>
        </Show>
        <Show when={file.publisherKey} fallback={
          <Show when={file.release} keyed fallback={
            <p>{tr("Publisher unverified. Check the source, permissions and SHA-256 before installing or updating. Packages start disabled.")}</p>
          }>{release =>
            <div class="ec-publisher">
              <strong class="ec-on">{tr("Verified against this build")}</strong>
              <p>{tr("This catalog matches the copy included with Zerus. It has no publisher signature. Check permissions before installing. Packages start disabled.")}</p>
              <div class="ec-key"><span>{tr("GitHub commit")}</span><code dir="ltr">{release.commit}</code></div>
              <div class="ec-key"><span>{tr("Catalog SHA-256")}</span><code dir="ltr">{release.digest}</code></div>
            </div>
          }</Show>
        }>{key =>
          <div class="ec-publisher">
            <strong class="ec-on">{tr("Signature verified")}</strong>
            <Show when={file.repository} fallback={
              <p>{tr("Check that this key belongs to the publisher and the catalog is current. Review permissions before installing.")}</p>
            }>
              <RepositorySource file={file} remember={source.remember} claimReview={props.claimReview} />
              <RepositoryNotice />
            </Show>
            <PublisherKey value={key()} />
            <Show when={file.edition} fallback={<p>{tr("This catalog has no edition number or expiry date.")}</p>}>
              {edition => <EditionDetails edition={edition()} />}
            </Show>
          </div>
        }</Show>
        <Show when={file.withdrawn.length}>
          <WithdrawalList entries={file.withdrawn} manage={props.manage} />
        </Show>
        <For each={props.unavailable}>{row =>
          <article class="ec-card" data-incompatible-package={row.id}>
            <header><h4><bdi dir="ltr">{row.id}</bdi> <span class="chip tabular">{row.version}</span></h4>
              <span class="ec-state">{tr("Newer API required")}</span></header>
            <p>{mismatchLabel(row)}</p>
            <div class="ec-key"><code dir="ltr">{row.slot}</code><code dir="ltr">SHA-256 {row.digest}</code></div>
          </article>
        }</For>
        <Show when={props.listings.length}>
          <div class="ec-grid">
            <For each={props.listings}>{entry =>
              <article class="ec-card" data-file-package={entry.reference.id}>
                <PackageCard entry={entry} manage={props.manage} claimReview={props.claimReview} repositoryFailed={source.showRepository} />
              </article>
            }</For>
          </div>
        </Show>
      </section>
    }</Show>
    <Show when={props.entries.length}>
      <p>{tr("Included with Zerus and available offline. Review permissions before installing. New packages start disabled.")}</p>
    </Show>
    <div class="ec-grid">
      <For each={props.entries}>{entry =>
        <article class="ec-card" data-kind={entry.kind} data-setting={"catalog-" + entry.id}>
          {entry.kind === "kit" ? <KitCard entry={entry} claimReview={props.claimReview} />
            : <PackageCard entry={entry} manage={props.manage} claimReview={props.claimReview} />}
        </article>
      }</For>
      <Show when={props.showImport && packages.supported()}>
        <div class="ec-card ec-import">
          <header><span class="ec-mark"><Icon name="file-text" size={19} /></span><h4>{tr("Your own JSON file")}</h4></header>
          <p>{tr("Open a package, profile or kit from another computer. Review its contents before making changes.")}</p>
          <footer>
            <PackageImport label={tr("Import package…")} before={props.claimReview} installed={props.manage} />
            <button type="button" class="btn small" disabled={!settingsAvailable()}
              onClick={() => { props.claimReview(); setImporting(true); }}>{tr("Import profile or kit…")}</button>
          </footer>
          <Show when={importing()}><ExtensionProfiles initial="import" close={() => setImporting(false)} /></Show>
        </div>
      </Show>
    </div>
  </section>;
}
