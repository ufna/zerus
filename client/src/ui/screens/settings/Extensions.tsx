import { bundledWorkflows } from "../../../extensions/bundledWorkflows";
import { For, Show, batch, createEffect, createMemo, createSignal, on, onMount } from "solid-js";
import { inTauri } from "../../../bridge";
import {
  extensionOption, extensionOptions, optionIds, setExtensionOption, type OptionId,
} from "../../../extensions/options";
import {
  AGENT_TEAMS_ID, isRequiredExtension, extensionConfigured, extensionEnabled, extensionIds, extensions, extensionsReady, featureContract, featureSupported, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingNeedsRetry, settingsAvailable } from "../../../store/settings";
import { Group, Row, SectionHead, Select, Switch, ToggleRow } from "./ui";
import { CatalogSearch } from "../../components/CatalogSearch";
import { catalogFields, extensionCatalog, widgetExamples, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { widgetFields } from "../../../extensions/widgetContract";
import { reviewListing } from "../../../extensions/packageImpact";
import { featureDetails } from "../../../extensions/featureDetails";
import { activityDisplayNames } from "../../../extensions/inspectorSlots";
import { capabilities, providerAdapters } from "../../../extensions/providerAdapters";
import { providerRegistry, type InstalledProvider } from "../../../extensions/localProviders";
import { inspectorLabel, metricLabel, packages, validPackageId, type PackagePreview } from "../../../extensions/packages";
import { launcherVisible, setLauncherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { launcherOrder, type LayoutKind } from "../../../extensions/layouts";
import { Dropdown } from "../../lib/Dropdown";
import { Icon } from "../../lib/icons";
import { ExtensionOrder } from "./ExtensionOrder";
import { ExtensionProfiles } from "./ExtensionProfiles";
import { ProviderAdapters, providerRequirements, providerSummary } from "./ProviderAdapters";
import { LocalProviders, localProviderKey } from "./LocalProviders";
import { LocalPackages } from "./ExtensionPackages";
import { ExtensionCatalog, LinkedCatalogPackage } from "./ExtensionCatalog";
import { CatalogWithdrawals, useCatalogFile } from "./CatalogFile";
import { BuiltinVersions, PackageCompatibility, widgetLocations } from "./PackageCompatibility";
import { ExtensionPublishers } from "./ExtensionPublishers";
import { ExtensionSources } from "./ExtensionSources";
import { ExtensionDiagnostics } from "./ExtensionDiagnostics";
import { extensionsPaused } from "../../../extensions/diagnostics";
import { ExtensionUpdates, usePackageUpdates } from "./ExtensionUpdates";
import { storefrontFields } from "../../../extensions/catalogStorefront";
import { TeamHandoffs } from "../TeamHandoff";
import { WasmMetrics } from "./WasmMetrics";
import { platform } from "../../../store/shortcuts";
import { residents } from "../../../extensions/resident";
import { setPage } from "../../../store/ui";
import { AgentTeamsCard, teamsPreviewState } from "./Teams";
import { ExtensionCard } from "./ExtensionCard";
import { openSettings, type SectionId } from "./sections";

// Group metadata only. Registering another contribution in a slot puts it
// beside related controls without loading the contribution for discovery.
const workspace = trNoop("Workspace"), sessions = trNoop("Sessions");
const activity = trNoop("Activity"), tasks = trNoop("Tasks and Teams");
const groups = {
  "messaging.adapter": trNoop("Integrations"),
  "overview.block": workspace, "workspace.page": workspace, "analytics.tab": trNoop("Analytics"),
  "session.inspector": sessions, "session.tab": sessions, "composer.launcher": sessions,
  "activity.reply": activity, "activity.history": activity, "activity.tasks": activity,
  "tasks.attachment": tasks, "teams.phase": tasks,
} satisfies Record<(typeof extensions)[ExtensionId]["slot"], string>;
function sectionTitle(id: ExtensionId) {
  const feature = extensions[id];
  return "group" in feature ? feature.group : groups[feature.slot];
}
const sections = [...new Set([...Object.values(groups), ...extensionIds.map(sectionTitle)])].map(title => ({
  title, ids: extensionIds.filter(id => sectionTitle(id) === title),
}));
const featureIcons = {
  "messaging.adapter": "send",
  "overview.block": "layout-dashboard", "workspace.page": "monitor", "analytics.tab": "activity",
  "session.inspector": "panel-right", "session.tab": "terminal", "composer.launcher": "mic",
  "activity.reply": "message-square", "activity.history": "file-text", "activity.tasks": "list-todo",
  "tasks.attachment": "paperclip", "teams.phase": "users",
} satisfies Record<keyof typeof groups, string>;
const relatedSettings: Partial<Record<ExtensionId, { section: SectionId; label: string }>> = {
  "messaging.telegram": { section: "telegram", label: trNoop("Telegram") },
  "session.processes": { section: "processes", label: trNoop("Processes") },
  "teams.observed-timing": { section: "teams", label: trNoop("Agent Teams") },
  "workspace.model-servers": { section: "modelservers", label: trNoop("Model servers") },
  "composer.recording": { section: "voice", label: trNoop("Voice input") },
};

function saveStatus() {
  const [saving, setSaving] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  async function save(write: () => Promise<boolean>) {
    if (saving()) return;
    setSaving(true);
    setFailed(false);
    try {
      setFailed(!await write());
    } finally {
      setSaving(false);
    }
  }
  return {
    save, disabled: () => !settingsAvailable() || saving(),
    error: <Show when={failed()}><p class="set-foot" role="alert">{tr("Could not save this extension setting. Try again.")}</p></Show>,
  };
}

function OptionSetting(props: { id: OptionId }) {
  const option = extensionOptions[props.id];
  const status = saveStatus();
  const disabled = () => status.disabled() || (option.owner !== "local-packages" && !extensionConfigured(option.owner));
  const value = () => extensionOption(props.id);
  return <div class="extension-option" data-setting={props.id}>
    {option.kind === "switch" ?
      <ToggleRow label={option.label} checked={value() === true} disabled={disabled()}
        onChange={on => status.save(() => setExtensionOption(props.id, on))} /> :
      <Row label={option.label} for={props.id} disabled={disabled()}>
        <Select id={props.id} label={option.label} value={String(value())} disabled={disabled()}
          options={option.choices.map(n => ({ value: String(n), label: String(n) }))}
          onChange={raw => {
            const choice = option.choices.find(n => String(n) === raw);
            if (choice !== undefined) void status.save(() => setExtensionOption(props.id, choice));
          }} />
      </Row>}
    {status.error}
  </div>;
}

function Options(props: { owner: ExtensionId | "local-packages" }) {
  return <For each={optionIds.filter(id => extensionOptions[id].owner === props.owner)}>
    {id => <OptionSetting id={id} />}
  </For>;
}

function ExtensionSetting(props: { id: ExtensionId; expanded: boolean; select(id?: string): void }) {
  if (props.id === AGENT_TEAMS_ID) return <AgentTeamsCard expanded={props.expanded} select={props.select} />;
  const status = saveStatus();
  const change = (on: boolean) => status.save(() => setExtensionEnabled(props.id, on));
  const feature = extensions[props.id];
  const required = isRequiredExtension(props.id);
  const enabled = () => extensionConfigured(props.id);
  const paused = () => !required && enabled() && extensionsPaused();
  const available = () => featureSupported(props.id) && (required || settingsAvailable());
  const details = createMemo(() => featureDetails(props.id));
  const link = relatedSettings[props.id];
  return <ExtensionCard kind="feature" id={props.id} title={tr(feature.label)} location={details().location}
    icon={<Icon name={"icon" in feature ? feature.icon : featureIcons[feature.slot]} size={17} />} summary={tr(feature.hint)}
    status={!available() ? tr("Unavailable") : required ? tr("Required") : paused() ? tr("Paused for diagnostics") : enabled() ? tr("Enabled") : tr("Disabled")}
    tone={!available() || paused() ? "neutral" : enabled() ? "active" : "muted"}
    expanded={props.expanded} onExpand={open => props.select(open ? props.id : undefined)}
    control={!required && <Switch label={feature.label} checked={enabled()} disabled={!available() || status.disabled()}
      onChange={change} />}
    footer={<>
        <Show when={feature.slot === "messaging.adapter" && settingNeedsRetry("extensions/" + props.id)} fallback={status.error}>
          <p class="set-foot" role="alert">
            {enabled()
              ? tr("Messaging is on, but Zerus could not save this setting. It may turn off after a restart.")
              : tr("Messaging is paused, but Zerus could not save this setting. It may resume after a restart.")}{" "}
            <button type="button" class="btn small" disabled={!available() || status.disabled()}
              onClick={() => change(enabled())}>{tr("Retry")}</button>
          </p>
        </Show>
        <Options owner={props.id} />
    </>}>
    <p>{details().requirement}</p>
    <Show when={(link?.section !== "modelservers" && feature.slot !== "messaging.adapter") || extensionEnabled(props.id) ? link : undefined}>{target =>
      <div class="set-actions">
        <button type="button" class="btn small" onClick={() => openSettings(target().section)}>
          <Icon name="settings" size={14} />{tr(target().label)}
        </button>
      </div>
    }</Show>
    <BuiltinVersions contracts={[featureContract(props.id)]} />
  </ExtensionCard>;
}

const filters = {
  all: trNoop("All"), providers: trNoop("Providers"), features: trNoop("Built-in features"),
  packages: trNoop("Local packages"), disabled: trNoop("Disabled and hidden"),
  catalog: trNoop("Catalog"),
};
type Filter = keyof typeof filters;
type Secondary = "publishers" | "sources" | "updates" | "wasm" | "handoffs";
const primary = (key: Filter | Secondary): key is Filter => Object.hasOwn(filters, key);
const normalize = (s: string) => s.toLowerCase().replaceAll("ё", "е").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
const names = (s: string) => s + " " + tr(s);
const optionNames = (owner: ExtensionId | "local-packages") => optionIds
  .filter(id => extensionOptions[id].owner === owner).map(id => names(extensionOptions[id].label));

export function ExtensionsSection(props: { reveal?: { anchor?: string } }) {
  const desktop = inTauri();
  onMount(() => { if (desktop) void providerRegistry.refresh(); });
  const installedProviders = () => desktop ? providerRegistry.inventory()?.providers ?? [] : [];
  const [query, setQuery] = createSignal("");
  const [filter, setFilter] = createSignal<Filter | Secondary>("all");
  const [publisherQuery, setPublisherQuery] = createSignal("");
  const publishing = () => filter() === "publishers";
  const sources = () => filter() === "sources";
  const updating = () => filter() === "updates";
  const metrics = () => filter() === "wasm";
  const handoffs = () => filter() === "handoffs";
  const managing = () => primary(filter()) && filter() !== "catalog";
  const [layout, setLayout] = createSignal<LayoutKind>();
  const [diagnosing, setDiagnosing] = createSignal(false);
  const [developer, setDeveloper] = createSignal(false);
  const [replaceFile, setReplaceFile] = createSignal(false);
  const [packageTools, setPackageTools] = createSignal(false);
  const [returnTo, setReturnTo] = createSignal<Filter>("all");
  const [profiles, setProfiles] = createSignal(false);
  const [expanded, setExpanded] = createSignal<string>();
  const [metricLink, setMetricLink] = createSignal<{ anchor: string }>();
  const [linked, setLinked] = createSignal<{ entry?: CatalogPackage }>();
  // Only the most recently requested review may open after a native check.
  let latest = 0;
  const claimReview = () => {
    const ticket = ++latest;
    return () => ticket === latest;
  };
  const source = useCatalogFile(claimReview);
  const { file, expired, repository } = source;
  createEffect(on(file, () => setReplaceFile(false)));
  const updates = usePackageUpdates(file);
  const words = createMemo(() => normalize(query()).split(" ").filter(Boolean));
  // Match a whole registration before splitting punctuation. A personal
  // package and a trusted registration can legitimately share the same ID.
  const exactId = createMemo(() => {
    const id = query().trim().toLowerCase();
    if (installedProviders().some(item => item.id === id)) return id;
    if (!validPackageId(id)) return;
    if (Object.hasOwn(extensions, id) || providerAdapters.some(entry => entry.id === id)
      || extensionCatalog.some(entry => entry.kind === "package" && entry.id === id)
      || file()?.packages.some(entry => entry.reference.id === id)
      || file()?.unavailable?.some(entry => entry.id === id)
      || packages.snapshot()?.packages.some(item => item.manifest.id === id)) return id;
  });
  const matches = (...fields: string[]) => {
    if (!words().length) return true;
    const text = normalize(fields.join(" "));
    return words().every(word => text.includes(word));
  };
  const features = createMemo(() => extensionIds.filter(id => {
    if (exactId()) return exactId() === id;
    if (!words().length) return true;
    const item = extensions[id];
    const details = featureDetails(id);
    return matches(id, featureContract(id).slot, names(item.label), names(item.hint), names(sectionTitle(id)),
      details.location, details.requirement, ...optionNames(id));
  }));
  const ordered = createMemo(() => {
    const ids = launcherOrder();
    if (!ids) return providerAdapters;
    const rank = (id: LauncherId | undefined) => id ? ids.indexOf(id) : ids.length;
    return [...providerAdapters].sort((a, b) => rank(a.launcher) - rank(b.launcher));
  });
  const adapters = createMemo(() => {
    if (!words().length) return ordered();
    const id = exactId();
    if (id) return ordered().filter(entry => entry.id === id);
    return ordered().filter(entry => matches(entry.id, entry.label, providerSummary(entry), ...providerRequirements(entry),
      ...entry.contracts.map(contract => contract.slot),
      names(filters.providers), names(trNoop("Provider adapters")), ...entry.capabilities.flatMap(key =>
        [key, names(capabilities[key].label), names(capabilities[key].hint)])));
  });
  const providerFields = createMemo(() => [names(filters.providers), names(trNoop("Local providers")), names(trNoop("Add provider…")),
    names(trNoop("Workspace pages")), names(trNoop("Session tabs")), "Python .py provider.view/1"]);
  const providers = createMemo(() => installedProviders().filter(item => exactId()
    ? item.id === exactId() : matches(item.id, item.name, ...providerFields(),
      ...(item.session ? ["provider.session/1", names(trNoop("Agent sessions (%1)")), "Codex sessions", "Claude sessions",
        names(trNoop("Choose agents and computers")), ...(item.session.placements?.map(row => row.computer) ?? [])] : []))));
  const matchPackage = (item: PackagePreview, origin: "installed" | "catalog", extra: string[] = []) => {
    const manifest = item.manifest;
    const registered = reviewListing(item, origin);
    return matches(manifest.id, manifest.version, ...extra, ...manifest.requires.features, ...manifest.permissions,
      ...(registered ? catalogFields(registered) : []),
      ...manifest.contributes.flatMap(c => {
        if (c.slot === "overview.metric/1") return [c.id, metricLabel(c.query)];
        if (c.slot === "sessions.view/1") return [c.id, names(trNoop("Background sessions on connected computers"))];
        if (c.slot === "teams.phase/1") return [c.id, names(trNoop("Team phases")), names(trNoop("Phase progress"))];
        if (c.slot === "workspace.page/1") return [c.id, names(trNoop("Workspace pages")), names(trNoop("Local task board")),
          ...(c.workflow ? [names(trNoop("Workflow for new tasks")), c.workflow.api, ...c.workflow.stages.map(s => s.id)] : [])];
        if (c.slot === "session.tab/1") return [c.id, names(trNoop("Session tabs")), names(trNoop("Linked board tasks"))];
        if (c.slot === "session.widget/1") return [c.id, names(trNoop("Session widgets")), names(trNoop("Activity counts")),
          widgetLocations(c.widget), ...widgetFields(c.widget)];
        const fields = [c.id, inspectorLabel(c.query)];
        if (c.query === "activity.groups/1") {
          fields.push(names(activityDisplayNames[c.rules.display]), c.rules.display,
            ...c.rules.groups.flatMap(group => [group.id, ...group.kinds]));
        }
        return fields;
      }));
  };
  const localGroup = () => matches(names(filters.packages), names(trNoop("Import JSON…")),
    names(trNoop("Package diagnostics")), ...optionNames("local-packages"));
  // The host's saved comparison and import example remain discoverable
  // even when the last package requesting this card has been removed.
  const activityTools = () => matches(names(trNoop("Saved Activity snapshot")), names(trNoop("Activity example")),
    names(trNoop("Activity breakdown")), names(trNoop("Activity groups")), names(trNoop("Groups example"))) ||
    widgetExamples.some(({ manifest, widget }) => matches(names(trNoop("Session widgets")), names(trNoop("Package examples")),
      manifest.id, widget.title));
  const local = createMemo(() => {
    const id = exactId();
    return packages.snapshot()?.packages.filter(item =>
      id ? item.manifest.id === id : localGroup() || matchPackage(item, "installed")) ?? [];
  });
  // Discovery is separate from the inventory. No native previews on search.
  const listings = createMemo(() => file()?.packages.filter(entry =>
    exactId() ? entry.reference.id === exactId() : matchPackage(entry.item, "catalog", storefrontFields(entry))) ?? []);
  const unavailable = createMemo(() => file()?.unavailable?.filter(entry =>
    exactId() ? entry.id === exactId() : matches(entry.id, entry.version, entry.slot, ...storefrontFields(entry))) ?? []);
  const catalog = createMemo(() => {
    const id = exactId();
    const opened = file();
    return extensionCatalog.filter(entry => {
      // Show kits in developer tools or in an explicit kit search.
      if (entry.kind === "kit" && !developer() && !(words().length &&
        matches(names(entry.title), names(trNoop("Extension kit"))))) return false;
      if (id) {
        if (!(entry.kind === "kit" ? entry.references.some(ref => ref.id === id) : entry.id === id)) return false;
      } else if (words().length && !matches(...catalogFields(entry), ...storefrontFields(entry), names(filters.catalog),
        names(entry.kind === "kit" ? trNoop("Extension kit") : filters.packages))) return false;
      // Preserve source-specific trust and withdrawal reviews. Only collapse
      // an identical unsigned offer when the file row is actually visible.
      return entry.kind === "kit" || !opened || !!opened.publisherKey ||
        opened.withdrawn.some(w => w.id === entry.id && w.digest === entry.reference.digest) ||
        !listings().some(row => !row.proof && row.reference.id === entry.id &&
          row.reference.version === entry.reference.version && row.reference.digest === entry.reference.digest);
    });
  });
  const disabled = (id: ExtensionId) => id === AGENT_TEAMS_ID
    ? teamsPreviewState() === "off" : !isRequiredExtension(id) && settingsAvailable() && !extensionConfigured(id);
  const launcherStatus = saveStatus();
  const hidden = createMemo(() => adapters().filter(entry => entry.launcher && !launcherVisible(entry.launcher)));
  const disabledProviders = createMemo(() => providers().filter(item => !item.enabled));
  const counts = createMemo(() => ({
    providers: adapters().length + providers().length,
    features: features().length,
    packages: local().length,
    catalog: catalog().length + listings().length + unavailable().length,
    all: adapters().length + providers().length + features().length + local().length,
    disabled: hidden().length + disabledProviders().length + features().filter(disabled).length + local().filter(p => !p.enabled).length,
  }));
  const showing = (kind: Filter) => filter() === "all" || filter() === kind;
  const visibleAdapters = createMemo(() => showing("providers") ? adapters() : filter() === "disabled" ? hidden() : []);
  const visibleProviders = () => filter() === "disabled" ? disabledProviders() : providers();
  const showProviders = () => desktop && (showing("providers") || filter() === "disabled") &&
    (!!visibleProviders().length || (showing("providers") && !exactId() && (matches(...providerFields()) ||
      (platform === "linux" && matches(names(trNoop("Connect local console…")))))) ||
      (!!providerRegistry.issue() && !providerRegistry.inventory()));
  const toolsMatch = () => words().length > 0 && (localGroup() || activityTools());
  const showPackages = () => showing("packages") ? toolsMatch() || !!local().length || packages.failed() ||
    (filter() === "packages" && !words().length) : filter() === "disabled" && local().some(p => !p.enabled);
  const visible = (id: ExtensionId) => features().includes(id)
    && (showing("features") || (filter() === "disabled" && disabled(id)));
  const metricsMatch = () => platform !== "windows" && packages.supported() && (filter() === "packages" ||
    (filter() === "all" && words().length > 0 && matches("WebAssembly Wasm", names(trNoop("Executable metrics")))));
  const noMatches = () => {
    const key = filter();
    return primary(key) && !counts()[key];
  };
  function select(key: Filter) {
    batch(() => {
      setLinked(undefined);
      setMetricLink(undefined);
      setDeveloper(false);
      setReplaceFile(false);
      setPackageTools(false);
      setFilter(key);
    });
  }
  const reset = () => batch(() => { select("all"); setQuery(""); });
  // Match local tools without inflating the listing count or opening them.
  const searchTools = () => showing("catalog") && words().length > 0 && !exactId() && packages.supported();
  const developerMatch = createMemo(() => searchTools() && matches(names(trNoop("For developers")),
    names(trNoop("Features and versions")), names(trNoop("API versions"))));
  const importMatch = createMemo(() => searchTools() && !file() && !repository() && matches(names(trNoop("Import…")),
    names(trNoop("Open catalog file…")), names(trNoop("Import package…")), names(trNoop("Import profile or kit…")),
    names(trNoop("Paste catalog JSON…")), names(trNoop("Signed catalog"))));
  const catalogMatches = () => (filter() === "all" || (managing() && noMatches())) &&
    words().length > 0 && (counts().catalog > 0 || importMatch());
  function manage(id: string) {
    batch(() => { select("packages"); setQuery(id); });
    queueMicrotask(() => {
      if (!tools.isConnected) return;
      const row = tools.parentElement?.querySelector<HTMLElement>(`[data-package-id="${id}"]`);
      // Land on the package, away from immediate enable and disable actions.
      row?.focus({ preventScroll: true });
      row?.scrollIntoView?.({ block: "nearest" });
    });
  }
  function addedProvider(item: InstalledProvider) {
    if (!visibleProviders().includes(item)) setQuery("");
    setExpanded(localProviderKey(item));
    queueMicrotask(() => {
      if (!tools.isConnected) return;
      const row = tools.parentElement?.querySelector<HTMLButtonElement>(`[data-provider-id="${item.id}"] .extension-disclosure`);
      row?.focus({ preventScroll: true });
      row?.scrollIntoView?.({ block: "nearest" });
    });
  }
  // A sidebar search can jump to an item excluded by the current filters.
  createEffect(on(() => props.reveal, destination => {
    if (!destination) return;
    const install = destination.anchor?.startsWith("install-");
    const metric = destination.anchor?.startsWith("wasm-");
    // A website cannot replace an open confirmation or supersede a write.
    if ((install || metric) && (document.querySelector("dialog[open]") || packages.saving() || repository()?.pending === "write"
      || (providerRegistry.pending() && providerRegistry.pending() !== "list"))) return;
    claimReview();
    reset();
    setPublisherQuery("");
    setReturnTo("all");
    setDiagnosing(destination.anchor === "extension-diagnostics");
    if (install) {
      // Check the whole anchor against trusted data. Neither a search hit
      // nor a package from an open file may stand in for the linked offer.
      const entry = extensionCatalog.find((item): item is CatalogPackage => item.kind === "package" &&
        !!item.official && destination.anchor === `install-${item.id}@${item.reference.digest}`);
      setFilter("catalog");
      setLinked({ entry });
    }
    if (destination.anchor === "extension-packages" || destination.anchor === "extension-package-tools"
      || optionIds.some(id => destination.anchor === id && extensionOptions[id].owner === "local-packages")) {
      setFilter("packages");
      setPackageTools(true);
    }
    if (bundledWorkflows && destination.anchor === "extension-handoffs") setFilter("handoffs");
    if (destination.anchor === "extension-publishers") setFilter("publishers");
    if (destination.anchor === "extension-updates") setFilter("updates");
    if (destination.anchor === "extension-wasm" && platform !== "windows") setFilter("wasm");
    if (metric && destination.anchor) {
      setMetricLink({ anchor: destination.anchor });
      setFilter("wasm");
    }
    if (destination.anchor === "extension-sources") setFilter("sources");
    if (destination.anchor === "local-providers") setFilter("providers");
    if (destination.anchor === "extension-catalog" || destination.anchor?.startsWith("catalog-")) setFilter("catalog");
    setDeveloper(destination.anchor === "catalog-versions" || destination.anchor === "catalog-import" ||
      extensionCatalog.some(item => item.kind === "kit" && destination.anchor === "catalog-" + item.id));
    if (destination.anchor === "catalog-import") browse("import");
    setProfiles(destination.anchor === "extension-profiles");
    setLayout(destination.anchor === "launcher-order" ? "launchers" : destination.anchor === "plan-order" ? "plan" : undefined);
    const option = optionIds.find(id => id === destination.anchor);
    setExpanded(option ? extensionOptions[option].owner : destination.anchor);
  }));
  let tools!: HTMLDivElement;
  function browse(view: "bundled" | "file" | "import") {
    claimReview();
    batch(() => {
      if (view !== "import" || filter() !== "catalog") setQuery("");
      select("catalog");
      setDeveloper(view === "import");
      if (view === "import") {
        source.cancelRepository();
        setReplaceFile(!!file());
      }
    });
    queueMicrotask(() => {
      if (!tools.isConnected || filter() !== "catalog") return;
      const root = tools.parentElement;
      const picker = root?.querySelector<HTMLDetailsElement>(".ec-import");
      if (view === "import" && picker) picker.open = true;
      const target = view === "import" ? picker?.querySelector("summary") :
        root?.querySelector<HTMLElement>(view === "bundled" ? ".ec-card[data-kind]" : ".ec-file");
      target?.focus();
    });
  }
  function auxiliary(key: Secondary) {
    claimReview();
    setLinked(undefined);
    setMetricLink(undefined);
    const current = filter();
    if (primary(current)) setReturnTo(current);
    setFilter(key);
  }
  const secondary = () => !primary(filter());
  const catalogSide = () => (secondary() ? returnTo() : filter()) === "catalog";
  const moreOptions = () => [
    { value: "profiles", label: tr("Profiles…") },
    { value: "order", label: tr("Customize order") },
    { value: "diagnostics", label: tr("Troubleshoot extensions") },
    { value: "publishers", label: tr("Publishers") },
    { value: "sources", label: tr("Sources") },
    ...(platform !== "windows" && packages.supported() ? [{ value: "wasm", label: tr("Executable metrics") }] : []),
    ...(residents.available() ? [{ value: "services", label: tr("Local services") }] : []),
    ...(packages.supported() ? [
      ...(bundledWorkflows ? [{ value: "handoffs", label: tr("Planner history and team handoffs") }] : []),
      { value: "import", label: tr("Import…"), disabled: repository()?.pending === "write" },
      { value: "packages", label: tr("Package tools") },
      { value: "developer", label: tr("Developer tools") },
    ] : []),
  ];
  function more(key: string) {
    if (key === "import") return browse("import");
    if (key === "publishers" || key === "sources" || key === "wasm" || (bundledWorkflows && key === "handoffs")) return auxiliary(key);
    claimReview();
    if (key === "services") return setPage("services");
    if (key === "profiles") setProfiles(true);
    if (key === "order") setLayout("launchers");
    if (key === "diagnostics") setDiagnosing(true);
    if (key === "developer" || key === "packages") {
      batch(() => {
        setQuery("");
        select(key === "developer" ? "catalog" : "packages");
        setDeveloper(key === "developer");
        setPackageTools(key === "packages");
      });
    }
  }
  function back() {
    if (secondary()) setFilter(returnTo());
    else select(catalogSide() ? "catalog" : "all");
    queueMicrotask(() => tools.querySelector<HTMLButtonElement>('.extension-areas [aria-pressed="true"]')?.focus());
  }
  const focusFirst = () => {
    const root = tools.parentElement;
    if (publishing()) {
      root?.querySelector<HTMLElement>(".ep-publisher > summary, .ep-empty button")?.focus();
      return;
    }
    const target = root?.querySelector<HTMLElement>(".extension-disclosure, .ec-card, .pc-developers > summary")
      ?? root?.querySelector<HTMLElement>(".ec-discover, .ec-import > summary, .local-providers .btn:enabled, [data-setting=extension-packages] button:enabled");
    target?.focus();
  };

  return (
    <CatalogWithdrawals.Provider value={() => file()?.withdrawn}>
      <div class="extension-heading">
        <SectionHead title={trNoop("Extensions")} />
        <div class="extension-actions">
          <Show when={layout()}>
            <button type="button" class="btn small" onClick={() => setLayout(undefined)}>
              <Icon name="check" size={14} />{tr("Close order editor")}
            </button>
          </Show>
          <button type="button" class="btn small extension-update-link" hidden={!managing()}
            data-setting={managing() ? "extension-updates" : undefined} onClick={() => auxiliary("updates")}>
            <Icon name="download" size={15} />{tr("Updates")}
            <Show when={updates.ready().length}>{count => <span>{count()}</span>}</Show>
          </button>
          <Dropdown class="field extension-more" actionLabel={tr("More")} aria-label={tr("More")}
            data-setting="extension-profiles" value={null} options={moreOptions()} onChange={more} />
        </div>
        <Show when={diagnosing() || extensionsPaused()}>
          <ExtensionDiagnostics expanded={diagnosing()} toggle={setDiagnosing} />
        </Show>
      </div>
      <Show when={profiles()}><ExtensionProfiles close={() => setProfiles(false)} /></Show>
      <Show when={layout()}>{kind =>
        <ExtensionOrder kind={kind()} select={setLayout} />
      }</Show>
      <div class="extension-tools" ref={tools}>
        <div class="extension-navigation">
          <div class="extension-areas" role="group" aria-label={tr("Extensions")}>
            <button type="button" aria-pressed={!catalogSide()} data-area="manage"
              onClick={() => { if (!managing() || packageTools()) select("all"); }}>
              <Icon name="layers" size={17} />{tr("My extensions")}<span>{counts().all}</span>
            </button>
            <button type="button" aria-pressed={catalogSide()} data-filter="catalog"
              data-setting="extension-catalog" onClick={() => select("catalog")}>
              <Icon name="box" size={17} />{tr(filters.catalog)}<span>{counts().catalog}</span>
            </button>
          </div>
          <Show when={!handoffs() && !metrics() && !sources() && !updating() && !linked()}>
            <CatalogSearch label={publishing() ? tr("Search publishers and packages") : tr("Search extensions and capabilities")}
              value={publishing() ? publisherQuery() : query()}
              onChange={value => publishing() ? setPublisherQuery(value) : setQuery(value)} openFirst={focusFirst} />
          </Show>
        </div>
        <div class="extension-filters" hidden={!managing()} role="group" aria-label={tr("Filter extensions")}>
          <For each={(Object.keys(filters) as Filter[]).filter(key => key !== "catalog")}>{key =>
            <button type="button" aria-pressed={filter() === key} data-filter={key} onClick={() => select(key)}>
              {tr(filters[key])} <span>{counts()[key]}</span>
            </button>
          }</For>
        </div>
        <Show when={secondary() || developer() || packageTools()}>
          <div class="extension-context" data-setting={secondary() ? "extension-" + filter() : packageTools() ? "extension-package-tools" : undefined}>
            <button type="button" class="btn small" onClick={back}>
              <Icon name="chevron-left" size={14} />{catalogSide() ? tr("Back to Catalog") : tr("Back to My extensions")}
            </button>
            <Show when={!secondary()}><strong>{developer() ? tr("Developer tools") : tr("Package tools")}</strong></Show>
          </div>
        </Show>
      </div>
      <Show when={updating()}>
        <ExtensionUpdates updates={updates} file={file()} claimReview={claimReview} manage={manage}
          sources={() => auxiliary("sources")}
          repositoryFailed={error => { void source.showRepository(error); setFilter("catalog"); }}
          browse={() => browse(file() ? "file" : "bundled")} />
      </Show>
      <Show when={publishing()}>
        <ExtensionPublishers query={publisherQuery()} clear={() => setPublisherQuery("")} />
      </Show>
      <Show when={handoffs()}><TeamHandoffs /></Show>
      <Show when={metrics()}>
        <Show when={platform !== "windows" && packages.supported()}
          fallback={<p role="alert">{tr("Executable metrics require a compatible local Zerus CLI on Linux or macOS.")}</p>}>
          <WasmMetrics request={metricLink()} />
        </Show>
      </Show>
      <Show when={sources()}>
        <ExtensionSources source={source} browse={browse} />
      </Show>
      <Show when={expired() && !publishing()}>
        <p class="set-foot" role="status">{tr("Zerus closed the catalog because its validity period ended or the clock changed. Open a current edition.")}</p>
      </Show>
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Optional features stay off until Zerus can read them on startup.")}</p>
      </Show>
      {launcherStatus.error}
      <Show when={catalogMatches()}>
        <div class="ec-matches">
          <Show when={noMatches() && !showPackages() && !showProviders()}>
            <span role="status">{tr("No matches in this view.")}</span>
          </Show>
          <button type="button" class="btn small ec-discover" onClick={() => select("catalog")}>
            <Icon name="box" size={14} />
            {counts().catalog ? tr("View catalog matches (%1)", counts().catalog) : tr("Import in Catalog")}
            <Icon name="arrow-right" size={14} />
          </button>
        </div>
      </Show>
      <Show when={metricsMatch()}>
        <button type="button" class="btn small" onClick={() => auxiliary("wasm")}>
          <Icon name="cpu" size={15} />{tr("Executable metrics")}<Icon name="arrow-right" size={15} />
        </button>
      </Show>
      <Show when={filter() === "all" && developerMatch()}><PackageCompatibility /></Show>
      <Show when={linked()} keyed>{request =>
        <LinkedCatalogPackage entry={request.entry} manage={manage} claimReview={claimReview} back={() => browse("bundled")} />
      }</Show>
      <Show when={filter() === "catalog" && !linked()}>
        <ExtensionCatalog clearSearch={() => setQuery("")} resetKey={props.reveal} entries={catalog()} manage={manage} claimReview={claimReview}
          advanced={developer()} showImport={(developer() || importMatch()) && (!file() || replaceFile())}
          showDeveloper={(developer() && !words().length) || developerMatch()}
          source={source} listings={listings()} unavailable={unavailable()} />
      </Show>
      <Show when={showProviders()}>
        <LocalProviders entries={visibleProviders()} selected={expanded()} select={setExpanded} added={addedProvider} />
      </Show>
      <Show when={visibleAdapters().length}>
        <ProviderAdapters entries={visibleAdapters()} selected={expanded()} select={setExpanded}
          disabled={launcherStatus.disabled()} onChange={(id, on) => launcherStatus.save(() => setLauncherVisible(id, on))} />
      </Show>
      <LocalPackages visible={showPackages()} tools={packageTools() || toolsMatch()} browse={() => browse("bundled")} matches={p => local().includes(p) && (filter() !== "disabled" || !p.enabled)}>
        <Options owner="local-packages" />
      </LocalPackages>
      <For each={sections}>{section => {
        const ids = createMemo(() => section.ids.filter(visible));
        return <Show when={ids().length}><Group title={section.title}>
          <For each={ids()}>{id => <ExtensionSetting id={id} expanded={expanded() === id} select={setExpanded} />}</For>
        </Group></Show>;
      }}</For>
      <Show when={noMatches() && !metricsMatch() && !showPackages() && !showProviders() && !catalogMatches() && !developerMatch() && !importMatch()
        && !(filter() === "catalog" && repository())}>
        <div class="catalog-empty" role="status">{tr("No matching extensions")}
          <button type="button" class="btn small" onClick={() => filter() === "catalog" ? setQuery("") : reset()}>{tr("Clear filters")}</button>
        </div>
      </Show>
    </CatalogWithdrawals.Provider>
  );
}
