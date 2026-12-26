import { For, Show, batch, createEffect, createMemo, createSignal, on } from "solid-js";
import {
  extensionOption, extensionOptions, optionIds, setExtensionOption, type OptionId,
} from "../../../extensions/options";
import {
  extensionEnabled, extensionIds, extensions, extensionsReady, featureContract, featureSupported, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Group, Row, SectionHead, Select, Switch, ToggleRow } from "./ui";
import { CatalogSearch } from "../../components/CatalogSearch";
import { catalogFields, catalogPackageFor, extensionCatalog } from "../../../extensions/extensionCatalog";
import { featureDetails } from "../../../extensions/featureDetails";
import { capabilities, providerAdapters } from "../../../extensions/providerAdapters";
import { inspectorLabel, metricLabel, packages, validPackageId, type PackagePreview } from "../../../extensions/packages";
import { launcherVisible, setLauncherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { launcherOrder, type LayoutKind } from "../../../extensions/layouts";
import { Icon } from "../../lib/icons";
import { ExtensionOrder } from "./ExtensionOrder";
import { ExtensionProfiles } from "./ExtensionProfiles";
import { ProviderAdapters, providerRequirements, providerSummary } from "./ProviderAdapters";
import { LocalPackages } from "./ExtensionPackages";
import { ExtensionCatalog } from "./ExtensionCatalog";
import { CatalogWithdrawals, useCatalogFile } from "./CatalogFile";
import { BuiltinVersions, PackageCompatibility } from "./PackageCompatibility";
import { ExtensionCard } from "./ExtensionCard";
import { openSettings, type SectionId } from "./sections";

// Group metadata only. Registering another contribution in a slot puts it
// beside related controls without loading the contribution for discovery.
const workspace = trNoop("Workspace"), sessions = trNoop("Sessions");
const activity = trNoop("Activity"), tasks = trNoop("Tasks and Teams");
const groups = {
  "overview.block": workspace, "workspace.page": workspace, "analytics.tab": trNoop("Analytics"),
  "session.inspector": sessions, "session.tab": sessions, "composer.launcher": sessions,
  "activity.reply": activity, "activity.history": activity, "activity.tasks": activity,
  "tasks.attachment": tasks, "teams.phase": tasks,
} satisfies Record<(typeof extensions)[ExtensionId]["slot"], string>;
const sections = [...new Set(Object.values(groups))].map(title => ({
  title, ids: extensionIds.filter(id => groups[extensions[id].slot] === title),
}));
const featureIcons = {
  "overview.block": "layout-dashboard", "workspace.page": "monitor", "analytics.tab": "activity",
  "session.inspector": "panel-right", "session.tab": "terminal", "composer.launcher": "mic",
  "activity.reply": "message-square", "activity.history": "file-text", "activity.tasks": "list-todo",
  "tasks.attachment": "paperclip", "teams.phase": "users",
} satisfies Record<keyof typeof groups, string>;
const relatedSettings: Partial<Record<ExtensionId, { section: SectionId; label: string }>> = {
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
  const disabled = () => status.disabled() || (option.owner !== "local-packages" && !extensionEnabled(option.owner));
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
  const status = saveStatus();
  const feature = extensions[props.id];
  const enabled = () => extensionEnabled(props.id);
  const available = () => featureSupported(props.id) && settingsAvailable();
  const details = createMemo(() => featureDetails(props.id));
  const link = relatedSettings[props.id];
  return <ExtensionCard kind="feature" id={props.id} title={tr(feature.label)} location={details().location}
    icon={<Icon name={featureIcons[feature.slot]} size={17} />} summary={tr(feature.hint)}
    status={!available() ? tr("Unavailable") : enabled() ? tr("Enabled") : tr("Disabled")}
    tone={!available() ? "neutral" : enabled() ? "active" : "muted"}
    expanded={props.expanded} onExpand={open => props.select(open ? props.id : undefined)}
    control={<Switch label={feature.label} checked={enabled()} disabled={!available() || status.disabled()}
      onChange={on => status.save(() => setExtensionEnabled(props.id, on))} />}
    footer={<>{status.error}<Options owner={props.id} /></>}>
    <p>{details().requirement}</p>
    <Show when={link?.section !== "modelservers" || enabled() ? link : undefined}>{target =>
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
const normalize = (s: string) => s.toLowerCase().replaceAll("ё", "е").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
const names = (s: string) => s + " " + tr(s);
const optionNames = (owner: ExtensionId | "local-packages") => optionIds
  .filter(id => extensionOptions[id].owner === owner).map(id => names(extensionOptions[id].label));

export function ExtensionsSection(props: { reveal?: { anchor?: string } }) {
  const [query, setQuery] = createSignal("");
  const [filter, setFilter] = createSignal<Filter>("all");
  const [layout, setLayout] = createSignal<LayoutKind>();
  const [profiles, setProfiles] = createSignal(false);
  const [expanded, setExpanded] = createSignal<string>();
  // Only the most recently requested review may open after a native check.
  let latest = 0;
  const claimReview = () => {
    const ticket = ++latest;
    return () => ticket === latest;
  };
  const source = useCatalogFile(claimReview);
  const { file, expired, repository } = source;
  const words = createMemo(() => normalize(query()).split(" ").filter(Boolean));
  // Match a whole registration before splitting punctuation. A personal
  // package and a trusted registration can legitimately share the same ID.
  const exactId = createMemo(() => {
    const id = query().trim().toLowerCase();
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
    return matches(id, featureContract(id).slot, names(item.label), names(item.hint), names(groups[item.slot]),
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
  const matchPackage = (item: PackagePreview) => {
    const manifest = item.manifest;
    const registered = catalogPackageFor(item);
    return matches(manifest.id, manifest.version, ...manifest.requires.features, ...manifest.permissions,
      ...(registered ? catalogFields(registered) : []),
      ...manifest.contributes.flatMap(c => {
        if (c.slot === "overview.metric/1") return [c.id, metricLabel(c.query)];
        if (c.slot === "sessions.view/1") return [c.id, names(trNoop("Background sessions on connected computers"))];
        const fields = [c.id, inspectorLabel(c.query)];
        if (c.query === "activity.groups/1") {
          fields.push(names(c.rules.display === "bars" ? trNoop("Bars") : trNoop("Counts")),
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
    names(trNoop("Activity breakdown")), names(trNoop("Activity groups")), names(trNoop("Groups example")));
  const local = createMemo(() => {
    const id = exactId();
    return packages.snapshot()?.packages.filter(item =>
      id ? item.manifest.id === id : localGroup() || matchPackage(item)) ?? [];
  });
  // Discovery is separate from the inventory. No native previews on search.
  const listings = createMemo(() => file()?.packages.filter(entry =>
    exactId() ? entry.reference.id === exactId() : matchPackage(entry.item)) ?? []);
  const unavailable = createMemo(() => file()?.unavailable?.filter(entry =>
    exactId() ? entry.id === exactId() : matches(entry.id, entry.version, entry.slot)) ?? []);
  const catalog = createMemo(() => {
    const id = exactId();
    if (id) return extensionCatalog.filter(entry => entry.kind === "kit"
      ? entry.references.some(ref => ref.id === id) : entry.id === id);
    return !words().length ? extensionCatalog : extensionCatalog.filter(entry =>
      matches(...catalogFields(entry), names(filters.catalog), names(entry.kind === "kit" ? trNoop("Extension kit") : filters.packages)));
  });
  const disabled = (id: ExtensionId) => settingsAvailable() && !extensionEnabled(id);
  const launcherStatus = saveStatus();
  const hidden = createMemo(() => adapters().filter(entry => entry.launcher && !launcherVisible(entry.launcher)));
  const counts = createMemo(() => ({
    providers: adapters().length,
    features: features().length,
    packages: local().length,
    catalog: catalog().length + listings().length + unavailable().length,
    all: adapters().length + features().length + local().length,
    disabled: hidden().length + features().filter(disabled).length + local().filter(p => !p.enabled).length,
  }));
  const showing = (kind: Filter) => filter() === "all" || filter() === kind;
  const visibleAdapters = createMemo(() => showing("providers") ? adapters() : filter() === "disabled" ? hidden() : []);
  const showPackages = () => showing("packages") ? localGroup() || activityTools() || !!local().length :
    filter() === "disabled" && local().some(p => !p.enabled);
  const visible = (id: ExtensionId) => features().includes(id)
    && (showing("features") || (filter() === "disabled" && disabled(id)));
  const reset = () => batch(() => { setFilter("all"); setQuery(""); });
  // Match local tools without inflating the listing count or opening them.
  const searchTools = () => showing("catalog") && words().length > 0 && !exactId() && packages.supported();
  const developerMatch = createMemo(() => searchTools() && matches(names(trNoop("For developers")),
    names(trNoop("Features and versions")), names(trNoop("API versions"))));
  const importMatch = createMemo(() => searchTools() && !file() && !repository() && matches(names(trNoop("Import…")),
    names(trNoop("Open catalog file…")), names(trNoop("Import package…")), names(trNoop("Import profile or kit…")),
    names(trNoop("Paste catalog JSON…")), names(trNoop("Signed catalog"))));
  const catalogMatches = () => filter() === "all" && words().length > 0 && (counts().catalog > 0 || importMatch());
  function manage(id: string) {
    batch(() => { setFilter("packages"); setQuery(id); });
    queueMicrotask(() => {
      if (!tools.isConnected) return;
      const row = tools.parentElement?.querySelector<HTMLElement>(`[data-package-id="${id}"]`);
      // Land on the package, away from immediate enable and disable actions.
      row?.focus({ preventScroll: true });
      row?.scrollIntoView?.({ block: "nearest" });
    });
  }
  // A sidebar search can jump to an item excluded by the current filters.
  createEffect(on(() => props.reveal, destination => {
    if (!destination) return;
    claimReview();
    reset();
    if (destination.anchor === "extension-catalog" || destination.anchor?.startsWith("catalog-")) setFilter("catalog");
    setProfiles(destination.anchor === "extension-profiles");
    setLayout(destination.anchor === "launcher-order" ? "launchers" : destination.anchor === "plan-order" ? "plan" : undefined);
    const option = optionIds.find(id => id === destination.anchor);
    setExpanded(option ? extensionOptions[option].owner : destination.anchor);
  }));
  let tools!: HTMLDivElement;
  const focusFirst = () => {
    const root = tools.parentElement;
    const target = root?.querySelector<HTMLElement>(".extension-disclosure, .ec-card, .pc-developers > summary")
      ?? root?.querySelector<HTMLElement>(".ec-discover, .ec-import > summary, [data-setting=extension-packages] button:enabled");
    target?.focus();
  };

  return (
    <CatalogWithdrawals.Provider value={() => file()?.withdrawn}>
      <div class="extension-heading">
        <SectionHead title={trNoop("Extensions")} />
        <div class="extension-actions">
          <button type="button" class="btn small" aria-expanded={!!layout()}
            onClick={() => setLayout(layout() ? undefined : "launchers")}>
            <Icon name={layout() ? "check" : "rows-3"} size={14} />
            {layout() ? tr("Close order editor") : tr("Customize order")}
          </button>
          <button type="button" class="btn small" data-setting="extension-profiles" aria-haspopup="dialog"
            onClick={() => { claimReview(); setProfiles(true); }}>
            <Icon name="layers" size={14} />{tr("Profiles…")}
          </button>
        </div>
      </div>
      <Show when={profiles()}><ExtensionProfiles close={() => setProfiles(false)} /></Show>
      <Show when={layout()}>{kind =>
        <ExtensionOrder kind={kind()} select={setLayout} />
      }</Show>
      <div class="extension-tools" ref={tools}>
        <div class="extension-navigation">
          <div class="extension-areas" role="group" aria-label={tr("Extensions")}>
            <button type="button" aria-pressed={filter() !== "catalog"} data-area="manage"
              onClick={() => { if (filter() === "catalog") setFilter("all"); }}>
              <Icon name="layers" size={17} />{tr("My extensions")}<span>{counts().all}</span>
            </button>
            <button type="button" aria-pressed={filter() === "catalog"} data-filter="catalog"
              data-setting="extension-catalog" onClick={() => setFilter("catalog")}>
              <Icon name="box" size={17} />{tr(filters.catalog)}<span>{counts().catalog}</span>
            </button>
          </div>
          <CatalogSearch label={tr("Search extensions and capabilities")} value={query()} onChange={setQuery}
            openFirst={focusFirst} />
        </div>
        <div class="extension-filters" hidden={filter() === "catalog"} role="group" aria-label={tr("Filter extensions")}>
          <For each={(Object.keys(filters) as Filter[]).filter(key => key !== "catalog")}>{key =>
            <button type="button" aria-pressed={filter() === key} data-filter={key} onClick={() => setFilter(key)}>
              {tr(filters[key])} <span>{counts()[key]}</span>
            </button>
          }</For>
        </div>
      </div>
      <Show when={expired()}>
        <p class="set-foot" role="status">{tr("Zerus closed the catalog because its validity period ended or the clock changed. Open a current edition.")}</p>
      </Show>
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Optional features stay off until Zerus can read them on startup.")}</p>
      </Show>
      {launcherStatus.error}
      <Show when={catalogMatches()}>
        <button type="button" class="btn small ec-discover" onClick={() => setFilter("catalog")}>
          <Icon name="box" size={14} />
          {counts().catalog ? tr("View catalog matches (%1)", counts().catalog) : tr("Import in Catalog")}
          <Icon name="arrow-right" size={14} />
        </button>
      </Show>
      <Show when={filter() === "all" && developerMatch()}><PackageCompatibility /></Show>
      <Show when={filter() === "catalog" && (file() || repository() || catalog().length || developerMatch() || importMatch())}>
        <ExtensionCatalog entries={catalog()} manage={manage} claimReview={claimReview} showImport={!words().length || importMatch()}
          showDeveloper={!words().length || developerMatch()} source={source} listings={listings()} unavailable={unavailable()} />
      </Show>
      <Show when={visibleAdapters().length}>
        <ProviderAdapters entries={visibleAdapters()} selected={expanded()} select={setExpanded}
          disabled={launcherStatus.disabled()} onChange={(id, on) => launcherStatus.save(() => setLauncherVisible(id, on))} />
      </Show>
      <LocalPackages visible={showPackages()} matches={p => local().includes(p) && (filter() !== "disabled" || !p.enabled)}>
        <Options owner="local-packages" />
      </LocalPackages>
      <For each={sections}>{section => {
        const ids = createMemo(() => section.ids.filter(visible));
        return <Show when={ids().length}><Group title={section.title}>
          <For each={ids()}>{id => <ExtensionSetting id={id} expanded={expanded() === id} select={setExpanded} />}</For>
        </Group></Show>;
      }}</For>
      <Show when={!counts()[filter()] && !showPackages() && !catalogMatches() && !developerMatch() && !importMatch()
        && !(filter() === "catalog" && repository())}>
        <div class="catalog-empty" role="status">{tr("No matching extensions")}
          <button type="button" class="btn small" onClick={() => filter() === "catalog" ? setQuery("") : reset()}>{tr("Clear filters")}</button>
        </div>
      </Show>
    </CatalogWithdrawals.Provider>
  );
}
