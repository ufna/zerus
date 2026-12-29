import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
import { supportsVersion, type ApiVersion } from "../../../extensions/apiVersions";
import { LEGACY_OUTCOME_DISPLAY, TOOL_FAILURE_RATE_MINOR } from "../../../extensions/legacyToolOutcomes";
import { activityDisplayNames } from "../../../extensions/inspectorSlots";
import { readPackageContracts, requiredMinor, type SlotContract } from "../../../extensions/packageContracts";
import type { Widget } from "../../../extensions/widgetContract";
import {
  inspectorLabel, metricLabel, type InspectorQuery, type MetricQuery, type PackageManifest, type SlotMismatch,
} from "../../../extensions/packages";
import { tr } from "../../../i18n";
import { Icon } from "../../lib/icons";
import "../../styles/package-compatibility.css";

export function packageSlotName(slot: string) {
  switch (slot) {
    case "overview.metric/1": return tr("Overview metrics");
    case "sessions.view/1": return tr("Session views");
    case "teams.phase/1": return tr("Team phases");
    case "workspace.page/1": return tr("Workspace pages");
    case "session.tab/1": return tr("Session tabs");
    case "session.inspector/1": return tr("Session side panel");
    case "session.widget/1": return tr("Session widgets");
    default: return slot;
  }
}

export function widgetLocations(widget: Widget) {
  return widget.placements.map(p => p === "inspector" ? tr("Session side panel") : tr("Widgets tab")).join(", ");
}

const version = (slot: string, minor: number) => slot.split("/")[1] + "." + minor;

export function mismatchLabel(row: SlotMismatch) {
  return tr("%1 requires API %2. This computer supports %3.", packageSlotName(row.slot),
    version(row.slot, row.required), version(row.slot, row.supported));
}

function purpose(slot: string) {
  switch (slot) {
    case "overview.metric/1": return tr("Count sessions across all computers in this window.");
    case "sessions.view/1": return tr("Find sessions with background work.");
    case "teams.phase/1": return tr("Follow the selected phase in Agent Teams preview.");
    case "workspace.page/1": return tr("Create and review tasks on a separate local board.");
    case "session.tab/1": return tr("See board tasks linked to the selected computer and conversation.");
    case "session.inspector/1": return tr("Follow the plan and the work of agents.");
    case "session.widget/1": return tr("Show counts and percentages from the selected session’s loaded Activity");
  }
}

export function packageFeature(slot: string, query: string) {
  switch (slot) {
    case "overview.metric/1": return metricLabel(query as MetricQuery);
    case "sessions.view/1": return tr("Background sessions");
    case "teams.phase/1": return tr("Phase progress");
    case "workspace.page/1": return tr("Local task board");
    case "session.tab/1": return tr("Linked board tasks");
    case "session.inspector/1": return inspectorLabel(query as InspectorQuery);
    case "session.widget/1": return tr("Activity counts");
  }
}

function SupportedFeatures(props: { rows: SlotContract[] }) {
  const [technical, setTechnical] = createSignal(false);
  return <>
    <div class="pc-slots">
      <For each={props.rows}>{row =>
        <section class="pc-slot" aria-label={packageSlotName(row.slot)}>
          <div class="pc-about">
            <div class="pc-heading">
              <Icon size={16} name={row.slot === "overview.metric/1" ? "layout-dashboard" :
                row.slot === "sessions.view/1" ? "list-tree" : row.slot === "teams.phase/1" ? "users" :
                row.slot === "workspace.page/1" ? "layers" : row.slot === "session.tab/1" ? "link" :
                row.slot === "session.widget/1" ? "activity" : "panel-right"} />
              <strong>{packageSlotName(row.slot)}</strong>
              <span class="pc-version" title={tr("Available here %1", version(row.slot, row.minor))}>
                <span class="sr-only">{tr("Available here %1", version(row.slot, row.minor))}</span>
                <span aria-hidden="true">{version(row.slot, row.minor)}</span>
              </span>
            </div>
            <p>{purpose(row.slot)}</p>
          </div>
          <ul class="pc-features"><For each={row.queries}>{item => <>
            <li><span>{packageFeature(row.slot, item.query)}</span>
              <span>{tr("since %1", version(row.slot, item.since))}</span>
            </li>
            <Show when={item.query === "activity.groups/1" && row.minor >= TOOL_FAILURE_RATE_MINOR}>
              <li><span>{tr(activityDisplayNames[LEGACY_OUTCOME_DISPLAY])}</span>
                <span>{tr("since %1", version(row.slot, Math.max(item.since, TOOL_FAILURE_RATE_MINOR)))}</span>
              </li>
            </Show>
          </>}</For></ul>
        </section>
      }</For>
    </div>
    <details class="pc-identifiers" onToggle={event => setTechnical(event.currentTarget.open)}>
      <summary><Icon name="chevron-right" />{tr("Technical identifiers")}</summary>
      <Show when={technical()}>
        <For each={props.rows}>{row => <dl>
          <div><dt>{packageSlotName(row.slot)}</dt><dd><code dir="ltr">{row.slot}</code></dd></div>
          <For each={row.queries}>{item => <div>
            <dt>{packageFeature(row.slot, item.query)}</dt><dd><code dir="ltr">{item.query}</code></dd>
          </div>}</For>
        </dl>}</For>
      </Show>
    </details>
  </>;
}

function VersionTable(props: {
  label: string;
  rows: { label: string; required: string; available: string; supported: boolean }[];
}) {
  return (
    <table class="pc-versions" aria-label={props.label}>
      <thead><tr>
        <th scope="col">{tr("Capabilities")}</th>
        <th scope="col">{tr("Required version")}</th>
        <th scope="col">{tr("Available version")}</th>
      </tr></thead>
      <tbody><For each={props.rows}>{row =>
        <tr data-supported={row.supported}>
          <th scope="row">{row.label}</th>
          <td><span class="pc-version">{row.required}</span></td>
          <td><span class="pc-version">{row.available}</span></td>
        </tr>
      }</For></tbody>
    </table>
  );
}

const printed = (api: ApiVersion) => api.major + "." + api.minor;

// These contracts come from compiled registrations only. They are never
// added to the interfaces available to an imported data package.
export function BuiltinVersions(props: {
  contracts: readonly { slot: string; required: ApiVersion; available: ApiVersion }[];
}) {
  const [open, setOpen] = createSignal(false);
  return <details class="package-compatibility pc-builtin" onToggle={event => setOpen(event.currentTarget.open)}>
    <summary><Icon name="chevron-right" />{tr("API versions")}</summary>
    <Show when={open()}>
      <VersionTable label={tr("API versions")} rows={props.contracts.map(row => ({
        label: row.slot, required: printed(row.required), available: printed(row.available),
        supported: supportsVersion(row.available, row.required),
      }))} />
    </Show>
  </details>;
}

function PackageVersions(props: { manifest: PackageManifest; rows: SlotContract[] }) {
  const used = createMemo(() => props.rows.filter(row =>
    props.manifest.contributes.some(c => c.slot === row.slot)
  ).map(row => ({ ...row, required: requiredMinor(props.manifest, row) })));
  const supported = () => used().every(row => row.required <= row.minor);
  return <>
    <div class="pc-verdict" data-supported={supported()} role="status">
      <Icon name={supported() ? "check" : "triangle-alert"} size={16} />
      {supported() ? tr("This version of Zerus supports the features in this package.")
        : tr("Update Zerus to use this package.")}
    </div>
    <VersionTable label={tr("Package compatibility")} rows={used().map(row => ({
      label: packageSlotName(row.slot), required: version(row.slot, row.required),
      available: version(row.slot, row.minor), supported: row.required <= row.minor,
    }))} />
  </>;
}

// Loading version information is an explicit, local gesture. Reading the
// table never probes agents or rechecks the catalog over the network.
export function PackageCompatibility(props: { manifest?: PackageManifest }) {
  const [response, setResponse] = createSignal<SlotContract[] | null>();
  const [reading, setReading] = createSignal(false);
  // A partial response cannot establish that all requirements are met,
  // including when the package under review changes after the read.
  const contracts = createMemo(() => {
    const rows = response();
    if (rows && props.manifest?.contributes.some(c =>
      !rows.some(row => row.slot === c.slot && row.queries.some(q => q.query === c.query)))) return null;
    return rows;
  });
  let alive = true;
  onCleanup(() => { alive = false; });
  async function load() {
    if (reading() || contracts()) return;
    setReading(true);
    setResponse(undefined);
    const rows = await readPackageContracts().catch(() => null);
    if (!alive) return;
    setReading(false);
    setResponse(rows);
  }
  return <details class="package-compatibility" classList={{ "pc-developers": !props.manifest }}
    data-setting={props.manifest ? undefined : "catalog-versions"} onToggle={event => {
    if (event.target === event.currentTarget && event.currentTarget.open) void load();
  }}>
    <summary>
      <Icon name="chevron-right" />
      {props.manifest ? tr("Package compatibility") : tr("For developers")}
      <Show when={!props.manifest}><span>{tr("Features and versions")}</span></Show>
    </summary>
    <Show when={reading()}><div role="status">{tr("Checking…")}</div></Show>
    <Show when={contracts() === null}><div role="alert">{tr("Could not read the supported APIs.")}{" "}
      <button type="button" class="btn small" onClick={() => void load()}>{tr("Retry")}</button>
    </div></Show>
    <Show when={contracts()} keyed>{rows =>
      <Show when={props.manifest} fallback={<SupportedFeatures rows={rows} />}>
        {manifest => <PackageVersions manifest={manifest()} rows={rows} />}
      </Show>
    }</Show>
  </details>;
}
