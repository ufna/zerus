import { blockedCopy, safetyBlock } from "../../../extensions/incidentDecisions";
import { blockedMessage, PrivateReport, SafetyWarning } from "./ExtensionSafety";
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, onCleanup, onMount, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { catalogBlockReason, type CatalogEdition, type CatalogFile, type CatalogFileEntry } from "../../../extensions/catalogFile";
import { extensionsPaused } from "../../../extensions/diagnostics";
import { catalogText, verifyCatalogPackage, widgetExamples, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { ACTIVITY_WINDOW_LIMIT } from "../../../extensions/activityBreakdown";
import { offerOrigin, packageImpact, reviewListing, type PackageOrigin } from "../../../extensions/packageImpact";
import { profileLibraries } from "../../../extensions/profileManager";
import { comparePackage, matchesPackage, type ProfilePackage } from "../../../extensions/profilePackages";
import { packageNotice } from "../../../extensions/packageNotices";
import { ActivityRuleEditor } from "./ActivityRuleEditor";
import { BoardWorkflowPreview } from "../BoardWorkflowPreview";
import { ExtensionCard } from "./ExtensionCard";
import { EditionDetails, PublisherKey, RepositoryNotice, SourceFingerprint, WithdrawalNote, useWithdrawalCheck } from "./CatalogFile";
import { PackageCompatibility, mismatchLabel, packageFeature, widgetLocations } from "./PackageCompatibility";
import { PackageDiagnostics } from "./PackageDiagnostics";
import { ImpactDetails, PackagePreviewPanel, PackageSource } from "./PackageImpact";
import { permissionLabel } from "./ProfilePackages";
import { copyVerbatim } from "../../../bridge";
import activity from "../../../extensions/examples/activity.json";
import groups from "../../../extensions/examples/activity-groups.json";
import background from "../../../extensions/examples/background.json";
import inspector from "../../../extensions/examples/inspector.json";
import sample from "../../../extensions/examples/fleet-review.json";
import { activityDisplayNames, packageCards, toolFailureExplanation } from "../../../extensions/inspectorSlots";
import { LEGACY_OUTCOME_DISPLAY } from "../../../extensions/legacyToolOutcomes";
import { toolFailureCompatibility } from "../../../extensions/legacyToolOutcomesLabels";
import {
  MAX_INSTALLED_PACKAGES, MAX_PACKAGE_BYTES, boardWorkflow, isBoardSlot, isSlotMismatch, inspectorLabel, metricLabel, packages, usePackages,
  type InstalledPackage, type PackageChange, type PackageManifest, type PackagePreview,
} from "../../../extensions/packages";
import { tr, trNoop } from "../../../i18n";
import { Icon } from "../../lib/icons";
import { TextArea } from "../../lib/TextField";
import { SavedActivitySnapshot } from "../../sessions/PackageActivity";
import { Actions, Group } from "./ui";
import "../../styles/package-dialog.css";

function message(error: unknown) {
  if (isSlotMismatch(error)) return mismatchLabel(error);
  if (error && typeof error === "object" && "permissions" in error && Object.keys(error).length === 1) {
    const list = error.permissions;
    if (Array.isArray(list) && list.length > 0 && list.length <= 4 &&
        list.every(p => typeof p === "string" && /^[a-z][a-z.-]{0,62}\/1$/.test(p))) {
      return tr("Replace the permissions array with %1. Keep this order.", JSON.stringify(list));
    }
  }
  switch (error) {
    case "invalid": return tr("Check the JSON, package ID and contribution IDs. Unknown or repeated fields are rejected.");
    case "permissions": return tr("The requested permissions must match the contributions in order.");
    case "publisher": return tr("This package requires a signed catalog with its saved publisher key.");
    case "repository": return tr("The repository changed or could not be verified. Open it again before installing.");
    case "expired": return tr("This catalog has expired or is not valid yet. Check the computer clock or ask for a current edition.");
    case "blocked": return blockedMessage();
    case "sequence": return tr("This package requires a newer signed edition.");
    case "incompatible": return tr("The package requests an unsupported API or feature.");
    case "version": return tr("Use a three-part version number higher than the installed version.");
    case "limit": return tr("Check the limits of 64 KiB, four contributions and 16 installed packages. If within limits, try again shortly.");
    case "stale": return tr("The installed packages changed. Review the current versions and try again.");
    default: return tr("Could not verify the package state. Check the installed packages before trying again.");
  }
}

function groupRules(manifest: PackageManifest) {
  return manifest.contributes.find(c =>
    c.slot === "session.inspector/1" && c.query === packageCards["package-groups"].query)?.rules;
}

function updateDraft(manifest: PackageManifest): PackageManifest {
  const [major, minor, patch] = manifest.version.split(".");
  // The native contract caps each component at u32. Leave a larger version
  // choice to the author in the JSON step when the patch is already maximal.
  const version = Number(patch) < 0xffffffff ? `${major}.${minor}.${Number(patch) + 1}` : manifest.version;
  return { ...manifest, version };
}

function contributionSummary(manifest: PackageManifest) {
  return manifest.contributes.map(c => c.slot === "session.widget/1" ? c.widget.title : packageFeature(c.slot, c.query)).join(", ");
}

function hasBoard(item: PackagePreview | null) {
  return item?.manifest.contributes.some(c => isBoardSlot(c.slot));
}

function retainsBoard(item: InstalledPackage) {
  return item.boardAttached || hasBoard(item) || hasBoard(item.previous);
}

function Capabilities(props: { item: PackagePreview }) {
  const manifest = () => props.item.manifest;
  const breakdown = () => manifest().contributes.some(c =>
    c.slot === "session.inspector/1" && c.query === packageCards["package-activity"].query);
  const rules = () => groupRules(manifest());
  return <>
    <Show when={manifest().contributes.some(c => c.slot === "overview.metric/1")}>
      <p>{tr("Overview totals for all computers")}</p>
      <ul class="pkg-capabilities"><For each={manifest().contributes}>{c => c.slot === "overview.metric/1" && <li>{metricLabel(c.query)}</li>}</For></ul>
    </Show>
    <Show when={manifest().contributes.some(c => c.slot === "sessions.view/1")}>
      <p>{tr("Session views in the current selection")}</p>
      <ul class="pkg-capabilities"><li>{tr("Background sessions on connected computers")}</li></ul>
    </Show>
    <Show when={manifest().contributes.some(c => c.slot === "teams.phase/1")}>
      <p>{tr("In Agent Teams preview, Zerus counts accepted, remaining and cancelled tasks in the selected phase. The package receives no task text.")}</p>
    </Show>
    <Show when={manifest().contributes.some(c => c.slot === "workspace.page/1")}>
      <p>{tr("Create and review tasks on a separate local board.")}</p>
    </Show>
    <Show when={manifest().contributes.some(c => c.slot === "session.tab/1")}>
      <p>{tr("The Board tab shows only tasks linked to this computer and conversation. Matching the assignee alone is never enough.")}</p>
    </Show>
    <Show when={hasBoard(props.item)}>
      <p>{tr("Zerus keeps these records separate from Tasks. The package cannot read them or your messages.")}</p>
    </Show>
    <Show when={manifest().contributes.find(c => c.slot === "session.widget/1")} keyed>{({ id, widget }) => <>
      <p><strong><bdi>{widget.title}</bdi></strong> — {widgetLocations(widget)}</p>
      <p>{tr("Zerus counts up to %1 recent entries already loaded in Activity for the selected session. It skips inherited entries. The package receives no session text.", ACTIVITY_WINDOW_LIMIT)}</p>
      <Show when={widget.placements.includes("inspector")}>
        <p>{tr("The side panel shows the first row of each view.")}</p>
      </Show>
      <Show when={widget.placements.includes("tab")}>
        <p>{tr("The Widgets tab shows every row.")}</p>
      </Show>
      <Show when={widget.views.length > 1}>
        <p>{tr("The local command %1 switches between views.", id)}</p>
      </Show>
      <For each={widget.views}>{view => <>
        <p><strong><bdi>{view.name}</bdi></strong></p>
        <dl class="pkg-rules">
          <For each={view.rows}>{row =>
            <div><dt><bdi>{row.label}</bdi></dt><dd><code dir="ltr">
              {row.of ? tr("%1 out of %2", row.count.join(" + "), row.of.join(" + ")) : row.count.join(" + ")}
            </code></dd></div>
          }</For>
        </dl>
      </>}</For>
      <Show when={widget.views.some(v => v.rows.some(row => row.of))}>
        <p>{tr("Percentages show “No data” when the total is zero.")}</p>
      </Show>
    </>}</Show>
    <Show when={manifest().contributes.some(c => c.slot === "session.inspector/1")}>
      <p>{tr("Zerus shows counts for the selected session in the side panel. The package receives no session text.")}</p>
      <ul class="pkg-capabilities"><For each={manifest().contributes}>{c => c.slot === "session.inspector/1" && <li>{inspectorLabel(c.query)}</li>}</For></ul>
      <Show when={breakdown() || rules()}>
        <p>{tr("Zerus counts up to 256 recent entries already loaded in Activity, excluding inherited entries. Only you can start a separate count of retained history on this computer.")}</p>
      </Show>
      <Show when={breakdown()}>
        <p>{tr("You can save an anonymous snapshot for comparison. The package cannot read it.")}</p>
      </Show>
      <Show when={rules()}>{rule => <>
        <p>{tr("Zerus groups events by the kinds below. A Stop event with an assistant message counts as AgentMessage. Snapshots exclude custom groups.")}</p>
        <dl class="pkg-rules">
          <div><dt>{tr("Display")}</dt><dd>{tr(activityDisplayNames[rule().display])}</dd></div>
          <For each={rule().groups}>{group =>
            <div><dt><code>{group.id}</code></dt><dd><code>{group.kinds.join(", ")}</code></dd></div>
          }</For>
        </dl>
        <Show when={rule().display === LEGACY_OUTCOME_DISPLAY}><p>{tr(toolFailureExplanation)}</p></Show>
      </>}</Show>
    </Show>
  </>;
}

function PermissionGroup(props: { title: string; permissions: string[]; change?: "added" | "removed" }) {
  return <Show when={props.permissions.length}>
    <section classList={{ "pkg-added": props.change === "added", "pkg-removed": props.change === "removed" }}>
      <h4>{props.title}</h4>
      <ul><For each={props.permissions}>{permission =>
        <li><Icon name={props.change === "added" ? "plus" : props.change === "removed" ? "x" : "check"} />
          {permissionLabel(permission)}</li>
      }</For></ul>
    </section>
  </Show>;
}

function ReviewSummary(props: { item: PackagePreview; replacing?: InstalledPackage; origin: PackageOrigin; publisherKey?: string }) {
  const manifest = () => props.item.manifest;
  const entry = createMemo(() => reviewListing(props.item, props.origin, props.publisherKey));
  const previous = () => props.replacing?.manifest.permissions;
  return <>
    <header class="pkg-identity">
      <div>
        <h3><bdi><Show when={entry()} fallback={manifest().id}>{item => catalogText(item(), "title")}</Show></bdi></h3>
        <span class="chip tabular" dir="ltr">{manifest().version}</span>
        <Show when={entry()}><bdi dir="ltr">{manifest().id}</bdi></Show>
      </div>
      <p><Show when={entry()} fallback={contributionSummary(manifest())}>{item => catalogText(item(), "description")}</Show></p>
      <Show when={props.replacing}>{prior =>
        <p class="pkg-replaces">{tr("Replacing installed version %1", prior().manifest.version)}</p>
      }</Show>
    </header>
    <PackageSource item={props.item} origin={props.origin} publisherKey={props.publisherKey} />
    <PackagePreviewPanel item={props.item} />
    <Show when={boardWorkflow(manifest())}>{workflow =>
      <BoardWorkflowPreview workflow={workflow()} />
    }</Show>
    <Show when={props.replacing && (boardWorkflow(props.replacing.manifest) || boardWorkflow(manifest()))}>
      <p>{tr("Existing tasks keep their workflow.")}</p>
    </Show>
    <div class="pkg-grants">
      <Show when={previous()} fallback={
        <PermissionGroup title={tr("What this package can show")} permissions={manifest().permissions} />
      }>{prior => <>
        <PermissionGroup title={tr("Added permissions")} change="added"
          permissions={manifest().permissions.filter(p => !prior().includes(p))} />
        <PermissionGroup title={tr("Removed permissions")} change="removed"
          permissions={prior().filter(p => !manifest().permissions.includes(p))} />
        <PermissionGroup title={tr("Unchanged permissions")}
          permissions={manifest().permissions.filter(p => prior().includes(p))} />
      </>}</Show>
    </div>
  </>;
}

function Details(props: {
  item: PackagePreview; children?: JSX.Element; inCard?: boolean; replacing?: InstalledPackage; origin: PackageOrigin;
  impact?: ReturnType<typeof packageImpact>; publisherKey?: string;
}) {
  const manifest = () => props.item.manifest;
  return <div class="pkg-details">
    <Show when={props.inCard} fallback={<>
      <ReviewSummary item={props.item} origin={props.origin} replacing={props.replacing} publisherKey={props.publisherKey} />
      {props.children}
      <Show when={props.impact}>{info => <ImpactDetails impact={info()} />}</Show>
      <details class="pkg-explanation">
        <summary><Icon name="chevron-right" />{tr("How it works")}</summary>
        <Capabilities item={props.item} />
      </details>
    </>}>
      <PackageSource item={props.item} origin={props.origin} publisherKey={props.publisherKey} />
      <strong>{tr("Capabilities")}</strong>
      <Capabilities item={props.item} />
      <Show when={boardWorkflow(manifest())}>{workflow =>
        <BoardWorkflowPreview workflow={workflow()} />
      }</Show>
    </Show>
    <details class="pkg-permissions"><summary><Icon name="chevron-right" />{tr("Permissions")}</summary>
      <For each={manifest().permissions}>{name => <div>
        <span>{permissionLabel(name)} </span>
        <code dir="ltr">{name}</code>
      </div>}</For>
    </details>
    <Show when={props.inCard}>
      <details class="pkg-dependencies">
        <summary><Icon name="chevron-right" />{tr("Dependencies")}</summary>
        <p>{tr("Extensions API %1", manifest().requires.extensions)}</p>
        <For each={manifest().requires.features}>{feature => <div><code dir="ltr">{feature}</code></div>}</For>
      </details>
    </Show>
    <PackageCompatibility manifest={manifest()} />
    <details class="pkg-fingerprint">
      <summary><Icon name="chevron-right" />{tr("Package fingerprint")}</summary>
      <code dir="ltr">SHA-256 {props.item.digest}</code>
    </details>
    <Show when={props.inCard}><PrivateReport item={props.item} /></Show>
  </div>;
}

function expired(edition?: CatalogEdition) {
  const now = Date.now() / 1000;
  return !!edition && (now < edition.issuedAt || now >= edition.expiresAt);
}

function atCapacity() {
  return (packages.snapshot()?.packages.length ?? 0) >= MAX_INSTALLED_PACKAGES;
}

export function capacityHint() {
  return tr("All %1 package slots are in use. Remove a package to install another. You can still update installed packages.", MAX_INSTALLED_PACKAGES);
}

type Intent = { origin: HTMLElement; revision: number; requirement?: ProfilePackage; sourceCurrent?(): boolean; edition?: CatalogEdition } & (
  | { action: "import"; editItem?: InstalledPackage }
  | { action: "fixed"; review: Review; repositoryFailed?(error: string): void }
  | { action: "remove" | "rollback" | "enable" | "disable"; item: InstalledPackage }
);
type Review = {
  item: PackagePreview; change: Exclude<PackageChange, { action: "remember" }>; replacing?: InstalledPackage;
  origin: PackageOrigin;
  publisherKey?: string; publisherSequence?: number; edition?: CatalogEdition;
};

function importReview(text: string, item: PackagePreview, revision: number, origin: PackageOrigin,
  current?: InstalledPackage, listing?: CatalogFileEntry): Review {
  const { proof, edition } = listing ?? {};
  const pin = { text, digest: item.digest, id: item.manifest.id, revision, ...(proof && { proof }) };
  return { item, origin, replacing: current, publisherKey: proof?.publicKey, edition,
    publisherSequence: current?.publisherSequence, change: current
    ? { ...pin, action: "update", current: current.digest, ...(edition?.nextKey && { acceptNextKey: edition.nextKey }) }
    : { ...pin, action: "install" } };
}

function initialReview(intent: Intent): Review | undefined {
  if (intent.action === "import") return;
  if (intent.action === "fixed") return intent.review;
  return {
    item: intent.action === "rollback" ? intent.item.previous! : intent.item,
    origin: intent.action === "rollback" ? "rollback" : "installed",
    publisherKey: intent.item.publisherKey,
    publisherSequence: intent.item.publisherSequence,
    replacing: intent.action === "rollback" ? intent.item : undefined,
    change: { action: intent.action, current: intent.item.digest, revision: intent.revision, id: intent.item.manifest.id },
  };
}

function PackageDialog(props: { intent: Intent; close(changedId?: string): void }) {
  const withdrawn = useWithdrawalCheck();
  const intent = props.intent;
  const installed = intent.action === "import" ? intent.editItem : undefined;
  const [editing, setEditing] = createSignal(installed && updateDraft(installed.manifest));
  const [text, setText] = createSignal("");
  const [fileName, setFileName] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [review, setReview] = createSignal(initialReview(intent));
  const safetyBlocked = () => {
    const r = review();
    return !!r && r.change.action !== "disable" && r.change.action !== "remove" &&
      !!blockedCopy(packages.snapshot()?.incidents, r.item);
  };
  const installBlocked = () => review()?.change.action === "install" && atCapacity();
  const library = createMemo(profileLibraries);
  const impact = createMemo(() => {
    const r = review();
    return r && packageImpact(r.item, r.change.action, packages.snapshot(), library());
  });
  const title = () => editing() ? tr("Edit groups") :
    intent.action === "import" || intent.action === "fixed" ? review() ? tr("Review package") : tr("Import local package") :
    intent.action === "enable" ? tr("Enable package") : intent.action === "disable" ? tr("Disable package") :
    intent.action === "remove" ? tr("Remove package") : tr("Roll back package");
  const stale = () => intent.revision !== packages.snapshot()?.revision || intent.sourceCurrent?.() === false || expired(intent.edition);
  const staleMessage = () => expired(intent.edition) ? message("expired") : message("stale");
  let dialog!: HTMLDialogElement, body!: HTMLDivElement, titleNode!: HTMLHeadingElement, picker!: HTMLInputElement, alive = true;
  onMount(() => {
    dialog.showModal();
    if (editing() || review()) focusTitle();
  });
  onCleanup(() => {
    alive = false;
    dialog.close();
    if (intent.origin.isConnected) intent.origin.focus();
  });

  function focusTitle() {
    body.scrollTop = 0;
    titleNode.focus();
  }
  function cancel() {
    if (packages.saving()) return;
    if (editing() && review()) {
      setEditing(undefined);
      focusTitle();
    } else props.close();
  }
  function edit(value: string) {
    const oversize = value.length > MAX_PACKAGE_BYTES;
    setFileName("");
    setText(oversize ? "" : value);
    setError(oversize ? message("limit") : "");
    setReview(undefined);
  }
  function showJson(value: string) {
    edit(value);
    setEditing(undefined);
    const source = dialog.querySelector<HTMLDetailsElement>(".pkg-source");
    if (source) source.open = true;
    const examples = dialog.querySelector<HTMLDetailsElement>(".pkg-examples");
    if (examples) examples.open = false;
    dialog.querySelector("textarea")?.focus();
  }
  async function run(action: () => Promise<void>) {
    if (!alive || busy() || editing()) return;
    if (stale()) { setError(staleMessage()); return; }
    setError("");
    setBusy(true);
    try { await action(); }
    catch (e) {
      if (!alive) return;
      if (e === "repository" && intent.action === "fixed" && intent.review.change.proof?.repository &&
          intent.repositoryFailed && intent.sourceCurrent?.()) intent.repositoryFailed(message(e));
      else setError(message(e));
    }
    finally { if (alive) setBusy(false); }
  }
  function choose(file?: File) {
    if (!file) return;
    picker.value = "";
    void run(async () => {
      edit("");
      if (file.size > MAX_PACKAGE_BYTES) throw "limit";
      const bytes = await file.arrayBuffer();
      let value: string;
      try { value = new TextDecoder("utf-8", { fatal: true }).decode(bytes); }
      catch { throw "invalid"; }
      if (!alive) return;
      edit(value);
      setFileName(file.name);
      const source = dialog.querySelector<HTMLDetailsElement>(".pkg-source");
      if (source) source.open = false;
      focusTitle();
    });
  }
  async function inspect() {
    const input = text();
    const item = await packages.preview(input);
    if (!alive || stale()) return;
    if (intent.requirement && !matchesPackage(intent.requirement, item)) {
      setError(tr("This file does not match the profile. Check the package ID, version, permissions and fingerprint."));
      return;
    }
    const id = item.manifest.id;
    if (installed && installed.manifest.id !== id) {
      setError(tr("Keep the installed package ID when editing groups."));
      return;
    }
    const current = packages.snapshot()?.packages.find(p => p.manifest.id === id);
    if (installed && installed.digest !== current?.digest) throw "stale";
    if (current?.publisherKey) throw "publisher";
    setReview(importReview(input, item, intent.revision, "import", current));
    // Review replaces the invoking button. Keep keyboard focus in the
    // dialog without placing it on the newly available install action.
    focusTitle();
  }
  async function commit(change: PackageChange) {
    if (safetyBlocked() || (change.action === "install" && atCapacity())) return;
    const revision = await packages.change(change);
    packageNotice(change.action, change.id, revision);
    if (alive) props.close(change.id);
  }
  function actionLabel() {
    switch (review()?.change.action) {
      case "remove": return tr("Remove");
      case "enable": return tr("Enable");
      case "disable": return tr("Disable");
      case "rollback": return tr("Roll back");
      case "update": return review()?.edition?.nextKey ? tr("Update and change key") : tr("Update");
      default: return tr("Install");
    }
  }

  return <dialog ref={dialog} class="dlg pkg-dialog" aria-labelledby="pkg-title"
    onCancel={event => { event.preventDefault(); event.stopPropagation(); cancel(); }}>
    <div class="dlg-head">
      <Icon name={intent.action === "remove" ? "trash" : intent.action === "rollback" ? "rotate-ccw" : "box"} size={18} />
      <h2 id="pkg-title" ref={titleNode} tabIndex={-1}>{title()}</h2>
    </div>
    <div class="dlg-body" ref={body}>
      <Show when={intent.requirement}>{ref =>
        <p class="pkg-required">{tr("Required by the profile")} <bdi>{ref().id}</bdi> <span class="chip">{ref().version}</span></p>
      }</Show>
      <Show when={safetyBlocked()}><p class="notice pkg-version-warning" role="alert">{blockedMessage()}</p></Show>
      <Show when={installBlocked() || (!review() && intent.action === "import" && !installed && atCapacity())}>
        <p class="notice pkg-version-warning" role="status">{capacityHint()}</p>
      </Show>
      <Switch fallback={<>
        <Show when={installed} fallback={
          <div class="pkg-pick">
            <Icon name="file-text" size={20} />
            <p><Show when={fileName()} fallback={tr("Paste a JSON package or choose a UTF-8 file up to 64 KiB.")}>
              <bdi>{fileName()}</bdi>
            </Show></p>
            <button type="button" class="btn" disabled={busy()} onClick={() => picker.click()}>{tr("Choose file…")}</button>
            <input ref={picker} type="file" accept=".json,application/json" hidden disabled={busy()}
              onChange={event => choose(event.currentTarget.files?.[0])} />
          </div>
        }>{item => <p>{tr("Replacing installed version %1", item().manifest.version)}</p>}</Show>
        <details class="pkg-source" open={!!installed}>
          <summary><Icon name="chevron-right" />{tr("Paste or edit JSON")}</summary>
          <TextArea class="field mono" aria-label={tr("Package JSON")} spellcheck={false} disabled={busy()}
            value={text()} onInput={event => edit(event.currentTarget.value)} />
        </details>
        <Show when={!installed && !intent.requirement}>
          <details class="pkg-examples">
            <summary><Icon name="chevron-right" />{tr("Package examples")}</summary>
            <Actions>
              <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(sample, null, 2))}>{tr("Load example")}</button>
              <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(background, null, 2))}>{tr("Background view example")}</button>
              <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(inspector, null, 2))}>{tr("Side panel example")}</button>
              <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(activity, null, 2))}>{tr("Activity example")}</button>
              <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(groups, null, 2))}>{tr("Groups example")}</button>
              <For each={widgetExamples}>{({ manifest, widget }) =>
                <button class="btn small" disabled={busy()} onClick={() => showJson(JSON.stringify(manifest, null, 2))}>
                  {tr("%1 widget example", widget.title)}
                </button>
              }</For>
            </Actions>
          </details>
        </Show>
      </>}>
        <Match when={editing()} keyed>{manifest =>
          <ActivityRuleEditor manifest={manifest} apply={showJson} cancel={cancel} />}
        </Match>
        <Match when={review()}>{r => <>
          <WithdrawalNote item={r().item} publisherKey={r().publisherKey} publisherSequence={r().publisherSequence} />
          <Show when={r().change.action === "update" && r().edition && r().replacing && withdrawn(r().replacing!)}>
            <p class="notice pkg-version-warning">{tr("The rollback copy is withdrawn. Its warning will stay on this device. Earlier clients cannot open a package list with saved warnings.")}</p>
          </Show>
          <Details item={r().item} replacing={r().replacing} origin={r().origin} impact={impact()} publisherKey={r().publisherKey}>
            <p class="notice pkg-outcome" classList={{ danger: intent.action === "remove" }}>{intent.action === "remove" ? tr("This removes the package and its saved version from this device.") :
              intent.action === "disable" ? tr("The package stays installed. Its rollback copy and saved data are kept.") :
              intent.action === "enable" ? (intent.requirement
                ? tr("This enables the installed package on this device. The profile settings stay unchanged.")
                : tr("This enables the installed package on this device.")) :
              tr("Starts disabled. Enable it separately in My extensions. This package cannot run code or read messages.")}
              <Show when={intent.action === "remove"}>
                <Show when={intent.action === "remove" && retainsBoard(intent.item)}>
                  {" "}<strong>{tr("Removing this package permanently disconnects its board, including pending work. Reinstalling starts a new board. Disable it to keep using the same board later.")}</strong>
                </Show>
                {" "}{tr("Saved profiles and Activity snapshots stay on this computer. Reinstalling requires a new review.")}
              </Show>
              <Show when={intent.action === "rollback"}>
                {" "}{tr("This uses the only rollback copy. The version it replaces will no longer be available here.")}
              </Show>
              <Show when={r().change.action === "update" && r().replacing?.previous}>
                {" "}{tr("The current package replaces the previous rollback copy.")}
              </Show>
            </p>
          </Details>
          <Show when={["install", "update"].includes(r().change.action)}>
            <Switch>
              <Match when={r().item.manifest.contributes.some(c => c.slot === "session.widget/1")}>
                <p class="notice pkg-version-warning">{tr("Earlier clients cannot open the package list while a package or its rollback copy includes a session widget.")}</p>
              </Match>
              <Match when={groupRules(r().item.manifest)?.display === LEGACY_OUTCOME_DISPLAY}>
                <p class="notice pkg-version-warning">{tr(toolFailureCompatibility)}</p>
              </Match>
              <Match when={r().item.manifest.requires.minimum}>
                <p class="notice pkg-version-warning">{tr("Earlier clients cannot open the package list while a package or its rollback copy declares a minimum API version.")}</p>
              </Match>
            </Switch>
          </Show>
          <Show when={r().publisherKey}>{key => <div class="ec-publisher">
            <Show when={r().change.proof} keyed>{proof => proof.repository && <>
              <strong>{proof.repositoryMirror ? tr("HTTPS repository") : tr("Local test repository")}</strong>
              <SourceFingerprint value={proof.repositorySource} saved={proof.repositorySaved} />
              <RepositoryNotice managed={!!proof.repositoryMirror} />
            </>}</Show>
            <PublisherKey value={key()} />
            <Show when={r().edition}>{edition => <EditionDetails edition={edition()} />}</Show>
            <Show when={r().publisherSequence && r().change.action === "rollback"}>
              <p>{tr("Rolling back keeps the current update key and the last accepted edition number.")}</p>
            </Show>
            <Show when={r().edition && r().change.action === "update" && !r().publisherSequence}>
              <p>{tr("Future updates require a higher edition number. Earlier clients without edition support cannot read the package list.")}</p>
            </Show>
            <Show when={r().change.action === "install"}>
              <p>{tr("Installing saves this key on this computer. Only catalogs signed with this key can update this package.")}</p>
              <p>{tr("Older versions of Zerus cannot read the local package list while signed packages are installed.")}</p>
            </Show>
            <Show when={r().change.action === "remove"}>
              <p>{tr("Removing this package also forgets its publisher key.")}</p>
            </Show>
          </div>}</Show>
        </>}</Match>
      </Switch>
      <Show when={error() || (stale() && !busy())}>
        <p class="notice danger" role="alert">{error() || staleMessage()}</p>
      </Show>
    </div>
    <Show when={!editing()}><div class="dlg-foot">
      <button class="btn" disabled={packages.saving()} onClick={cancel}>{tr("Cancel")}</button>
      <span class="spacer" />
      <Show when={intent.action === "import" && review()}>{r => <>
        <button class="btn" disabled={busy()} onClick={() => showJson(text())}>{tr("Back")}</button>
        <Show when={!intent.requirement && groupRules(r().item.manifest)}>
          <button class="btn" disabled={busy() || stale()} onClick={() => {
            setEditing(r().item.manifest);
            focusTitle();
          }}>{tr("Edit groups…")}</button>
        </Show>
      </>}</Show>
      <Show when={review()} fallback={
        <button class="btn primary" disabled={busy() || stale() || !text().trim()} onClick={() => void run(inspect)}>{tr("Review package")}</button>
      }>{r => <button class={intent.action === "remove" ? "btn danger" : "btn primary"} disabled={busy() || stale() || installBlocked() || safetyBlocked()}
        onClick={() => void run(() => commit(r().change))}>{actionLabel()}</button>}</Show>
    </div></Show>
  </dialog>;
}

// Only these explicit gestures can leave the read-only profile review.
// The ordinary package dialog owns file validation and the final mutation.
export function ProfilePackageAction(props: { reference: ProfilePackage; bundled?: { text: string; item: PackagePreview } }) {
  const [intent, open] = createSignal<Intent>();
  const action = () => {
    const snapshot = packages.snapshot();
    if (!snapshot) return;
    const { reference: requirement, bundled } = props;
    if (bundled && (!matchesPackage(requirement, bundled.item) || !bundled.text.trim())) return;
    const { status, rollback, installed } = comparePackage(requirement, snapshot);
    if (safetyBlock(snapshot.incidents, requirement)) return { blocked: blockedMessage() };
    if (status === "missing" && atCapacity()) return { blocked: capacityHint() };
    const text = bundled?.text;
    const sourceCurrent = bundled && (() => {
      const live = props.bundled;
      return !!live && live.text === text && matchesPackage(requirement, live.item) && matchesPackage(props.reference, live.item);
    });
    const common = { revision: snapshot.revision, requirement, sourceCurrent };
    if (status === "disabled" && installed) return {
      label: tr("Review and enable…"), intent: { ...common, action: "enable" as const, item: installed },
    };
    if (status === "older" && installed?.publisherKey) return;
    // The kit reader already obtained a native preview for these exact bytes.
    // Freeze the proposed change on entry. Only the dialog can submit it,
    // and the native writer checks the bytes, digest and revision again.
    if (bundled && (status === "missing" || status === "older")) return {
      label: status === "missing" ? tr("Review installation…") : tr("Review update…"),
      intent: { ...common, action: "fixed" as const, review: importReview(bundled.text, bundled.item, snapshot.revision, "kit", installed) },
    };
    if (bundled && status !== "newer") return;
    if (rollback && installed && status !== "ready") return {
      label: tr("Review rollback…"), intent: { ...common, action: "rollback" as const, item: installed },
    };
    if (status === "missing" || status === "older") return {
      label: tr("Check package file…"), intent: { ...common, action: "import" as const },
    };
  };
  return <>
    <Show when={action()} keyed>{next => next.blocked !== undefined
      ? <p class="ec-warning">{next.blocked}</p>
      : <button class="btn small" type="button" disabled={packages.saving()} onClick={event => {
          open({ ...next.intent, origin: event.currentTarget });
        }}>{next.label}</button>
    }</Show>
    <Show when={intent()} keyed>{request =>
      <Portal><PackageDialog intent={request} close={() => open(undefined)} /></Portal>
    }</Show>
  </>;
}

// Catalog browsing only observes the existing snapshot. A review gesture
// verifies one manifest and pins its bytes to a separate confirmation.
type Listing = CatalogPackage | CatalogFileEntry;
export function CatalogPackageAction(props: {
  entry: Listing; catalog?: CatalogFile; claimReview?(): () => boolean; repositoryFailed?(error: string): void;
  linked?: boolean;
}) {
  const [intent, open] = createSignal<Intent>();
  const [checking, setChecking] = createSignal(false);
  const [error, setError] = createSignal<{ entry: Listing; text: string }>();
  const locked = () => checking() || packages.saving() || !!intent();
  let alive = true;
  onCleanup(() => { alive = false; });

  const action = () => {
    const snapshot = packages.snapshot();
    if (!snapshot) return;
    const entry = props.entry;
    const { status, installed } = comparePackage(entry.reference, snapshot);
    if (safetyBlock(snapshot.incidents, entry.reference)) return;
    if ((status === "missing" && atCapacity()) || catalogBlockReason(entry, installed)) return;
    const label = status === "missing" ? tr("Review installation…") : status === "older" ? tr("Review update…") :
      status === "disabled" ? tr("Review and enable…") : undefined;
    if (label) return { label, entry, status, installed, revision: snapshot.revision };
  };
  // Only a freshly mounted, digest-matched website request can open a
  // preview by itself. A later refresh or a cancellation never reopens it.
  let trigger: HTMLButtonElement | undefined;
  if (props.linked) {
    let consumed = false;
    createEffect(() => {
      if (consumed || (!packages.snapshot() && !packages.failed())) return;
      consumed = true;
      const selected = action();
      if (!selected || selected.status === "disabled") return;
      queueMicrotask(() => {
        if (alive && trigger?.isConnected && !document.querySelector("dialog[open]") &&
            packages.snapshot()?.revision === selected.revision) void review(trigger, true);
      });
    });
  }
  async function review(origin: HTMLElement, fromLink = false) {
    if (!alive || locked()) return;
    const selected = action();
    if (!selected) return;
    const { entry, revision, status, installed } = selected;
    if (fromLink && (!("kind" in entry) || !entry.official || (status !== "missing" && status !== "older"))) return;
    const catalog = props.catalog;
    const edition = "kind" in entry ? undefined : entry.edition;
    const current = props.claimReview?.();
    const sourceCurrent = () => props.entry === entry && props.catalog === catalog && (!current || current());
    function available() {
      if (!alive || !sourceCurrent()) return false;
      if (!expired(edition)) return true;
      setError({ entry, text: message("expired") });
      return false;
    }
    if (!available()) return;
    const common = { origin, revision, sourceCurrent, edition };
    setError(undefined);
    if (status === "disabled") {
      if (installed) open({ ...common, action: "enable", item: installed });
      return;
    }

    setChecking(true);
    try {
      const { item, text } = "kind" in entry ? await verifyCatalogPackage(entry)
        : { text: entry.text, item: await packages.preview(entry.text) };
      if (!available()) return;
      if (fromLink && document.querySelector("dialog[open]")) return;
      if (packages.saving() || revision !== packages.snapshot()?.revision) {
        setError({ entry, text: message("stale") });
        return;
      }
      if (!matchesPackage(entry.reference, item) || !text.trim()) throw "invalid";
      const listing = "kind" in entry ? undefined : entry;
      const source = listing ? offerOrigin(listing, catalog) : "bundled";
      open({ ...common, action: "fixed", review: importReview(text, item, revision, source, installed, listing),
        repositoryFailed: props.repositoryFailed });
    } catch {
      if (alive && sourceCurrent()) setError({ entry, text: tr("Could not verify the catalog package. Try again.") });
    } finally { if (alive) setChecking(false); }
  }
  return <>
    <Show when={safetyBlock(packages.snapshot()?.incidents, props.entry.reference)}><p class="ec-warning">{blockedMessage()}</p></Show>
    <Show when={action()}>{next =>
      <button ref={trigger} class="btn small ec-review" type="button" disabled={locked()} aria-busy={checking()}
        onClick={event => void review(event.currentTarget)}>
        {checking() ? tr("Checking…") : next().label}
      </button>
    }</Show>
    <Show when={error()?.entry === props.entry && error()?.text}>{message =>
      <p class="set-foot" role="alert">{message()}</p>}</Show>
    <Show when={intent()} keyed>{request =>
      <Portal><PackageDialog intent={request} close={() => {
        const card = request.origin.closest<HTMLElement>(".ec-card");
        open(undefined);
        // Wait for the initiating button to be enabled again. It can also
        // disappear if the review changed the installation state.
        queueMicrotask(() => {
          if (!alive || intent() || !card?.isConnected) return;
          (request.origin.isConnected && !request.origin.hasAttribute("disabled") ? request.origin : card).focus();
        });
      }} /></Portal>
    }</Show>
  </>;
}

export function PackageImport(props: { label: string; before(): void; installed?(id: string): void }) {
  const [intent, open] = createSignal<Intent>();
  return <>
    <button type="button" class="btn small" disabled={packages.saving() || !packages.snapshot()} onClick={event => {
      const snapshot = packages.snapshot();
      if (!snapshot || packages.saving() || intent()) return;
      props.before();
      open({ action: "import", origin: event.currentTarget, revision: snapshot.revision });
    }}>{props.label}</button>
    <Show when={intent()} keyed>{request =>
      <PackageDialog intent={request} close={id => {
        open(undefined);
        if (id) props.installed?.(id);
      }} />
    }</Show>
  </>;
}

export function LocalPackages(props: {
  children?: JSX.Element; visible?: boolean; tools?: boolean; browse?(): void; matches?(item: InstalledPackage): boolean;
}) {
  usePackages();
  const withdrawn = useWithdrawalCheck();
  const [intent, open] = createSignal<Intent>();
  const [error, setError] = createSignal("");
  const [copied, setCopied] = createSignal<string>();
  const library = createMemo(() => props.visible === false ? undefined : profileLibraries());
  const locked = () => packages.saving() || !packages.snapshot();
  async function toggle(item: InstalledPackage, origin: HTMLElement, review: boolean) {
    setError("");
    try {
      if (item.incompatible && !item.incompatible.wasEnabled) return;
      const action = item.enabled || item.incompatible ? "disable" : "enable";
      const snapshot = packages.snapshot();
      if (!snapshot?.packages.includes(item)) return;
      if (review) {
        open({ action, item, origin, revision: snapshot.revision });
        return;
      }
      const revision = await packages.change({ id: item.manifest.id, current: item.digest,
        action, revision: snapshot.revision });
      packageNotice(action, item.manifest.id, revision);
    } catch (e) { setError(message(e)); }
  }
  async function copy(item: InstalledPackage) {
    setError("");
    setCopied(undefined);
    try {
      await copyVerbatim(JSON.stringify(item.manifest, null, 2));
      setCopied(item.digest);
    } catch { setError(tr("Could not copy the package.")); }
  }
  const tools = () => props.tools !== false;
  return <Show when={props.visible !== false}><Group anchor="extension-packages" title={trNoop("Local packages")}
    hint={!packages.supported() ? trNoop("Open the desktop app to manage local packages.") :
      tools() ? trNoop("Add Overview counters, session views and side panel cards using JSON. Try an example or import your own package.") : undefined}>
    <Show when={tools()}>{props.children}</Show>
    <Show when={packages.supported()}>
      <Show when={tools() || packages.failed() || !packages.snapshot()?.packages.length}>
        <Actions>
          <Show when={tools()}>
            <PackageImport label={tr("Import JSON…")} before={() => setError("")} />
          </Show>
          <Show when={packages.failed()}>
            <button class="btn small" onClick={() => void packages.refresh()}>{tr("Retry")}</button>
          </Show>
          <Show when={!tools() && packages.snapshot()?.packages.length === 0 && props.browse}>
            <button class="btn small" type="button" onClick={() => props.browse?.()}>{tr("Catalog")}</button>
          </Show>
        </Actions>
      </Show>
      <Show when={packages.failed() || error()}>
        <p class="set-foot" role="alert">{packages.failed() ? message("storage") : error()}</p>
      </Show>
      <Show when={packages.snapshot()?.packages.some(item => item.enabled || item.incompatible?.wasEnabled)}>
        <p class="set-foot">{tr("Disabling a package keeps its files, rollback copy and saved data.")}</p>
      </Show>
      <For each={packages.snapshot()?.packages.filter(item => !props.matches || props.matches(item))}>{item => {
        const entry = reviewListing(item, "installed", item.publisherKey);
        const impact = createMemo(() => packageImpact(item, "installed", packages.snapshot(), library()));
        const disabling = () => item.enabled || !!item.incompatible;
        const review = () => disabling() ? impact().profiles.some(p => p.before === "enabled") :
          withdrawn(item) || !!impact().shared.length;
        return <ExtensionCard kind="package" id={item.manifest.id} version={item.manifest.version}
          title={entry ? catalogText(entry, "title") : item.manifest.id}
          summary={<>
            {entry ? catalogText(entry, "description") : contributionSummary(item.manifest)}
            <Show when={retainsBoard(item)}> {tr("Disabling the package keeps your board tasks.")}</Show>
            <Show when={impact().profiles.length}> <span class="chip">{tr("Profiles (%1)", impact().profiles.length)}</span></Show>
            <Show when={impact().shared.length}> <span class="chip">{tr("Shared views (%1)", impact().shared.length)}</span></Show>
            <Show when={item.publisherKey}> <span class="chip">{tr("Signed package")}</span></Show>
            <SafetyWarning item={item} enabled={item.enabled} />
            <Show when={item.previous}>{copy => <SafetyWarning item={copy()} rollback />}</Show>
            <WithdrawalNote item={item} publisherKey={item.publisherKey} />
            <Show when={item.incompatible}>{reason => <span class="ec-warning"> {mismatchLabel(reason())}
              {reason().wasEnabled && " " + tr("Paused here. It will run on a compatible client unless you disable it.")}
            </span>}</Show>
            {item.previous && <WithdrawalNote item={item.previous} rollback publisherKey={item.publisherKey} publisherSequence={item.publisherSequence} />}
          </>}
          status={item.incompatible ? tr("Newer API required") : !item.enabled ? tr("Disabled") :
            extensionsPaused() ? tr("Paused for diagnostics") : tr("Enabled")}
          tone={item.enabled && !extensionsPaused() ? "active" : "muted"}
          control={<Show when={!item.incompatible || item.incompatible.wasEnabled}><button class="btn small" disabled={locked() || (!disabling() && !!blockedCopy(packages.snapshot()?.incidents, item))} onClick={e => void toggle(item, e.currentTarget, review())}>
            {disabling() ? review() ? tr("Review and disable…") : tr("Disable") : review() ? tr("Review and enable…") : tr("Enable")}
          </button></Show>}
          footer={<Actions>
            <button class="btn small" onClick={() => void copy(item)}>{copied() === item.digest ? tr("Copied") : tr("Copy JSON")}</button>
            <Show when={!item.publisherKey && !item.incompatible && groupRules(item.manifest)}>
              <button class="btn small" disabled={locked()} onClick={e => {
                const snapshot = packages.snapshot();
                if (!snapshot?.packages.includes(item)) return;
                setError("");
                open({ action: "import", editItem: item, origin: e.currentTarget, revision: snapshot.revision });
              }}>{tr("Edit groups…")}</button>
            </Show>
            <Show when={item.previous && !item.rollbackIncompatible}>
              <button class="btn small" disabled={locked() || !!blockedCopy(packages.snapshot()?.incidents, item.previous!)} onClick={e => open({ action: "rollback", item,
                origin: e.currentTarget, revision: packages.snapshot()!.revision })}>{tr("Roll back…")}</button>
            </Show>
            <button class="btn small" disabled={locked()} onClick={e => open({ action: "remove", item,
              origin: e.currentTarget, revision: packages.snapshot()!.revision })}>{tr("Remove…")}</button>
          </Actions>}>
          <ImpactDetails impact={impact()} />
          <Details item={item} origin="installed" inCard publisherKey={item.publisherKey} />
          <Show when={item.rollbackIncompatible}>{reason =>
            <p class="ec-warning">{tr("Rollback unavailable.")} {mismatchLabel(reason())}</p>
          }</Show>
          <Show when={item.publisherKey}>{key =>
            <div class="ec-publisher">
              <PublisherKey value={key()} />
              <Show when={item.publisherSequence}>{number =>
                <strong>{tr("Last accepted edition %1", number())}</strong>
              }</Show>
              <p>{tr("Use a catalog signed with this key to update. A local edit needs a new package ID.")}</p>
            </div>
          }</Show>
        </ExtensionCard>;
      }}</For>
      <Show when={tools()}><PackageDiagnostics /></Show>
      <Show when={intent()} keyed>{i => <PackageDialog intent={i} close={() => open(undefined)} />}</Show>
    </Show>
    <SavedActivitySnapshot />
  </Group></Show>;
}
