import { For, Show, batch, createEffect, createMemo, createSignal, on } from "solid-js";
import {
  extensionOption, extensionOptions, optionIds, setExtensionOption, type OptionId,
} from "../../../extensions/options";
import {
  extensionEnabled, extensionIds, extensions, extensionsReady, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Group, Row, SectionHead, Select, ToggleRow } from "./ui";
import { CatalogSearch } from "../../components/CatalogSearch";
import { catalogFields, extensionCatalog } from "../../../extensions/extensionCatalog";
import { capabilities, providerAdapters } from "../../../extensions/providerAdapters";
import { inspectorLabel, metricLabel, packages, validPackageId, type InstalledPackage } from "../../../extensions/packages";
import { launcherVisible, setLauncherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { launcherOrder, type LayoutKind } from "../../../extensions/layouts";
import { Icon } from "../../lib/icons";
import { ExtensionOrder } from "./ExtensionOrder";
import { ExtensionProfiles } from "./ExtensionProfiles";
import { ProviderAdapters } from "./ProviderAdapters";
import { LocalPackages } from "./ExtensionPackages";
import { ExtensionCatalog } from "./ExtensionCatalog";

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

function ExtensionSetting(props: { id: ExtensionId }) {
  const status = saveStatus();
  return (
    <>
      <div class="extension-setting" data-setting={props.id}>
        <ToggleRow label={extensions[props.id].label} hint={extensions[props.id].hint}
          checked={extensionEnabled(props.id)} disabled={status.disabled()}
          onChange={on => status.save(() => setExtensionEnabled(props.id, on))} />
        {status.error}
      </div>
      <Options owner={props.id} />
    </>
  );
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
  const words = createMemo(() => normalize(query()).split(" ").filter(Boolean));
  const matches = (...fields: string[]) => {
    if (!words().length) return true;
    const text = normalize(fields.join(" "));
    return words().every(word => text.includes(word));
  };
  const features = createMemo(() => extensionIds.filter(id => {
    const item = extensions[id];
    return matches(id, item.slot, names(item.label), names(item.hint), names(groups[item.slot]), ...optionNames(id));
  }));
  const ordered = createMemo(() => {
    const ids = launcherOrder();
    if (!ids) return providerAdapters;
    const rank = (id: LauncherId | undefined) => id ? ids.indexOf(id) : ids.length;
    return [...providerAdapters].sort((a, b) => rank(a.launcher) - rank(b.launcher));
  });
  const adapters = createMemo(() => ordered().filter(entry => matches(entry.id, entry.label,
    names(trNoop("Provider adapters")), ...entry.capabilities.flatMap(key =>
      [key, names(capabilities[key].label), names(capabilities[key].hint)]))));
  const matchPackage = (item: InstalledPackage) => {
    const manifest = item.manifest;
    return matches(manifest.id, manifest.version, ...manifest.requires.features, ...manifest.permissions,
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
  // Keep a known ID intact. Otherwise "studio.inspector" also matches
  // every Studio package that requires the session.inspector slot.
  const exactPackage = createMemo(() => {
    const id = query().trim().toLowerCase();
    if (!validPackageId(id)) return;
    if (extensionCatalog.some(entry => entry.kind === "package" && entry.id === id)
      || packages.snapshot()?.packages.some(item => item.manifest.id === id)) return id;
  });
  const local = createMemo(() => {
    const id = exactPackage();
    return packages.snapshot()?.packages.filter(item =>
      id ? item.manifest.id === id : localGroup() || matchPackage(item)) ?? [];
  });
  // Discovery is separate from the inventory. No native previews on search.
  const catalog = createMemo(() => {
    const id = exactPackage();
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
    catalog: catalog().length,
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
  const catalogMatches = () => filter() === "all" && words().length > 0 && catalog().length > 0;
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
    setExpanded(providerAdapters.find(p => p.id === destination.anchor)?.id);
  }));
  let tools!: HTMLDivElement;
  const focusFirst = () => tools.parentElement?.querySelector<HTMLElement>(
    ".adapter-toggle, [data-setting=extension-packages] button:enabled, .extension-setting button:enabled, .ec-card summary, .ec-discover"
  )?.focus();

  return (
    <>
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
        <CatalogSearch label={tr("Search extensions and capabilities")} value={query()} onChange={setQuery}
          openFirst={focusFirst} />
        <div class="extension-filters" role="group" aria-label={tr("Filter extensions")}>
          <For each={Object.keys(filters) as Filter[]}>{key =>
            <button type="button" aria-pressed={filter() === key} data-filter={key}
              data-setting={key === "catalog" ? "extension-catalog" : undefined} onClick={() => setFilter(key)}>
              <Show when={key === "catalog"}><Icon name="box" size={14} /></Show>
              {tr(filters[key])} <span>{counts()[key]}</span>
            </button>
          }</For>
        </div>
      </div>
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Optional features stay off until Zerus can read them on startup.")}</p>
      </Show>
      {launcherStatus.error}
      <Show when={catalogMatches()}>
        <button type="button" class="btn small ec-discover" onClick={() => setFilter("catalog")}>
          <Icon name="box" size={14} />{tr("View catalog matches (%1)", catalog().length)}<Icon name="arrow-right" size={14} />
        </button>
      </Show>
      <Show when={filter() === "catalog" && catalog().length}>
        <ExtensionCatalog entries={catalog()} manage={manage} claimReview={claimReview} showImport={!words().length} />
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
          <For each={ids()}>{id => <ExtensionSetting id={id} />}</For>
        </Group></Show>;
      }}</For>
      <Show when={!counts()[filter()] && !showPackages() && !catalogMatches()}>
        <div class="catalog-empty" role="status">{tr("No matching extensions")}
          <button type="button" class="btn small" onClick={() => filter() === "catalog" ? setQuery("") : reset()}>{tr("Clear filters")}</button>
        </div>
      </Show>
    </>
  );
}
