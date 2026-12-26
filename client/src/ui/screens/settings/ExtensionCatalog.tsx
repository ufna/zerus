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
    <summary>{tr("Details")}</summary>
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

// A small illustration of the plan and Activity panels in the Studio kit.
function StudioArt() {
  return <svg class="ec-studio-art" viewBox="0 0 202 126" fill="none" aria-hidden="true">
    <g transform="rotate(-10 78 58)">
      <rect x="14" y="12" width="115" height="84" rx="12" class="ec-art-panel" />
      <path d="M29 30h41" stroke="currentColor" stroke-width="5" stroke-linecap="round" />
      <path d="M31 78V60m15 18V47m15 31V56m15 22V41m15 37V53" stroke="currentColor"
        stroke-width="8" stroke-linecap="round" opacity=".8" />
    </g>
    <g transform="rotate(6 131 78)" stroke-linecap="round">
      <rect x="78" y="37" width="111" height="79" rx="12" class="ec-art-panel" />
      <path d="M111 56h55m-55 20h42m-42 20h49" stroke="currentColor" opacity=".4" stroke-width="5" />
      <path d="m92 55 4 4 7-8m-11 24 4 4 7-8" stroke="currentColor" stroke-width="3" />
      <circle cx="97" cy="96" r="5" stroke="currentColor" stroke-width="2" opacity=".45" />
    </g>
  </svg>;
}

function KitCard(props: { entry: CatalogKit; claimReview: ClaimReview }) {
  const entry = props.entry;
  const [kit, setKit] = createSignal<ExtensionKit>();
  const [checking, setChecking] = createSignal(false);
  const [error, setError] = createSignal("");
  const ready = createMemo(() => entry.references.filter(ref => comparePackage(ref, packages.snapshot()).status === "ready").length);
  const locked = () => checking() || !!kit() || packages.saving() || !packages.snapshot() || !settingsAvailable();
  let trigger!: HTMLButtonElement;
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
    <StudioArt />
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
    <Show when={packages.supported()}>
      <footer>
        <button ref={trigger} type="button" class="btn small primary" disabled={locked()} onClick={() => void review()}>
          {checking() ? tr("Checking…") : tr("Review kit…")}
        </button>
        <Show when={error()}><p role="alert">{error()}</p></Show>
      </footer>
    </Show>
    <Permissions references={entry.references} />
    <Show when={kit()} keyed>{verified =>
      <ExtensionProfiles initial={verified} close={() => {
        setKit(undefined);
        queueMicrotask(() => { if (alive && trigger?.isConnected && !locked()) trigger.focus(); });
      }} />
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
    if (conflict() === "unsigned-local") return tr("Unsigned local copy");
    if (conflict() === "unsigned-offer") return tr("Signed catalog required");
    if (conflict() === "key") return tr("Different publisher key");
    const state = comparison();
    if (state.status === "missing") return tr("Available");
    if (state.status === "ready") return tr("Enabled");
    if (state.status === "disabled") return tr("Installed, disabled");
    return statusLabel(state);
  };
  const warning = () => {
    switch (conflict()) {
      case "handover":
        return tr("A key change requires a package signed with the original key. Ask the publisher for a regular edition for a first install.");
      case "sequence":
        return tr("Use a signed edition higher than %1.", comparison().installed!.publisherSequence!);
      case "unsigned-local":
        return tr("Verify the catalog and confirm the key with the publisher through a separate channel. In Manage, copy the JSON and note your settings before removing the local package and its rollback copy. Review and install the signed package separately.");
      case "unsigned-offer":
        return tr("This package requires a signed catalog with its saved publisher key.");
      case "key":
        return tr("This offer cannot replace the installed package. Check the original source in Local packages.");
    }
  };

  const glyph = icon(bundled ? entry.manifest : entry.item.manifest);
  return <>
    <header>
      <span class="ec-mark" data-icon={glyph}><Icon name={glyph} size={20} /></span>
      <h4>{bundled ? tr(entry.title) : <bdi dir="ltr">{id}</bdi>}</h4>
      <Show when={packages.snapshot() && (comparison().status !== "missing" || conflict())}>
        <span class="ec-state" data-status={conflict() ? "different" : comparison().status}
          classList={{ "ec-on": !conflict() && comparison().status === "ready" }} role="status">{label()}</span>
      </Show>
    </header>
    <Show when={!bundled}><span class="chip tabular">{entry.reference.version}</span></Show>
    <p>{bundled ? tr(entry.description) : entry.reference.permissions.map(permissionLabel).join(", ")}</p>
    <Show when={conflict()}><p class="ec-warning">{warning()}</p></Show>
    <Show when={packages.supported()}>
      <footer>
        <CatalogPackageAction entry={entry} claimReview={props.claimReview} repositoryFailed={props.repositoryFailed} />
        <Show when={comparison().installed}>
          <button type="button" class="btn small" onClick={() => props.manage(id)}>{tr("Manage")}</button>
        </Show>
      </footer>
    </Show>
    <Permissions references={[entry.reference]} />
  </>;
}

export function ExtensionCatalog(props: {
  entries: readonly CatalogEntry[]; showDeveloper: boolean; manage(id: string): void; claimReview: ClaimReview;
  source: ReturnType<typeof useCatalogFile>; listings: readonly CatalogFileEntry[]; unavailable: readonly UnavailablePackage[];
}) {
  const [importing, setImporting] = createSignal(false);
  const source = props.source;
  let catalog!: HTMLElement;
  function showFile(file?: CatalogFile) {
    source.open(file);
    queueMicrotask(() => {
      if (!catalog.isConnected || source.file() !== file) return;
      const target = catalog.querySelector<HTMLElement>(file ? ".ec-file" : ".ec-import > summary");
      (target ?? catalog.parentElement?.querySelector<HTMLElement>("[data-filter=catalog]"))?.focus();
    });
  }
  onCleanup(source.cancelRepository);
  return <section class="extension-catalog" ref={catalog} aria-label={tr("Extension catalog")}>
    <Show when={!packages.supported()}><p>{tr("Open the desktop app to manage local packages.")}</p></Show>
    <Show when={packages.supported() && packages.failed()}>
      <div class="ec-contents" role="alert">{tr("Package list unavailable")}
        <button type="button" class="btn small" onClick={() => void packages.refresh()}>{tr("Retry")}</button>
      </div>
    </Show>
    <Show when={source.file()} keyed fallback={
      <Show when={source.repository()} fallback={
        <Show when={packages.supported()}>
          <details class="ec-import">
            <summary><Icon name="plus" size={16} />{tr("Import…")}<Icon name="chevron-down" size={14} /></summary>
            <div class="ec-import-body">
              <strong>{tr("Package, profile or kit")}</strong>
              <p>{tr("Open a package, profile or kit from another computer. Review its contents before making changes.")}</p>
              <footer>
                <PackageImport label={tr("Import package…")} before={props.claimReview} installed={props.manage} />
                <button type="button" class="btn small" disabled={!settingsAvailable()}
                  onClick={() => { props.claimReview(); setImporting(true); }}>{tr("Import profile or kit…")}</button>
              </footer>
              <Show when={importing()}><ExtensionProfiles initial="import" close={() => setImporting(false)} /></Show>
              <CatalogFilePicker open={showFile} claimReview={props.claimReview} testRepository={() => source.showRepository()} />
            </div>
          </details>
        </Show>
      }>
        <RepositoryPanel source={source} />
      </Show>
    }>{file =>
      <section class="ec-file" tabindex="-1" aria-label={catalogTitle(file)}>
        <header class="ec-contents">
          <Icon name="file-text" size={17} />
          <h4>{catalogTitle(file)} <bdi dir="ltr">{file.namespace}</bdi></h4>
          <span>{tr("Packages in file (%1)", file.packages.length + (file.unavailable?.length ?? 0))}</span>
          <Show when={file.repository}>
            <button type="button" class="btn small" onClick={() => void source.checkRepository()}>
              {tr("Refresh repository")}
            </button>
          </Show>
          <button type="button" class="btn small" onClick={() => { props.claimReview(); showFile(); }}>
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
          <WithdrawalList entries={file.withdrawn} proof={file.withdrawalProof} manage={props.manage}
            repositoryFailed={() => {
              if (source.file() === file) void source.showRepository(
                tr("The repository changed or could not be verified. Open it again before installing."));
            }} />
        </Show>
        <For each={props.unavailable}>{row =>
          <article class="ec-card" tabindex="-1" aria-label={row.id} data-incompatible-package={row.id}>
            <header><h4><bdi dir="ltr">{row.id}</bdi> <span class="chip tabular">{row.version}</span></h4>
              <span class="ec-state">{tr("Newer API required")}</span></header>
            <p>{mismatchLabel(row)}</p>
            <div class="ec-key"><code dir="ltr">{row.slot}</code><code dir="ltr">SHA-256 {row.digest}</code></div>
          </article>
        }</For>
        <Show when={props.listings.length}>
          <div class="ec-grid">
            <For each={props.listings}>{entry =>
              <article class="ec-card" tabindex="-1" aria-label={entry.reference.id} data-file-package={entry.reference.id}>
                <PackageCard entry={entry} manage={props.manage} claimReview={props.claimReview} repositoryFailed={source.showRepository} />
              </article>
            }</For>
          </div>
        </Show>
      </section>
    }</Show>
    <Show when={props.entries.length}>
      <div class="ec-intro">
        <h3>{tr("Available offline")}</h3>
        <p>{tr("Review permissions before installing. New packages start disabled.")}</p>
      </div>
    </Show>
    <div class="ec-grid">
      <For each={props.entries}>{entry =>
        <article class="ec-card" tabindex="-1" aria-label={tr(entry.title)} data-kind={entry.kind} data-setting={"catalog-" + entry.id}>
          {entry.kind === "kit" ? <KitCard entry={entry} claimReview={props.claimReview} />
            : <PackageCard entry={entry} manage={props.manage} claimReview={props.claimReview} />}
        </article>
      }</For>
    </div>
    <Show when={props.showDeveloper && packages.supported()}><PackageCompatibility /></Show>
  </section>;
}
