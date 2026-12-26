import { For, Show, createSignal } from "solid-js";
import { readPackageContracts, requiredMinor, type SlotContract } from "../../../extensions/packageContracts";
import type { PackageManifest, SlotMismatch } from "../../../extensions/packages";
import { tr } from "../../../i18n";

function name(slot: string) {
  switch (slot) {
    case "overview.metric/1": return tr("Overview metrics");
    case "sessions.view/1": return tr("Session views");
    case "session.inspector/1": return tr("Session side panel");
    default: return slot;
  }
}

const version = (slot: string, minor: number) => slot.split("/")[1] + "." + minor;

export function mismatchLabel(row: SlotMismatch) {
  return tr("%1 requires API %2. This computer supports %3.", name(row.slot),
    version(row.slot, row.required), version(row.slot, row.supported));
}

// Loading version information is an explicit, local gesture. Reading the
// table never probes agents or rechecks the catalog over the network.
export function PackageCompatibility(props: { manifest?: PackageManifest }) {
  const [contracts, setContracts] = createSignal<SlotContract[]>();
  const [failed, setFailed] = createSignal(false);
  let reading = false;
  async function load() {
    if (reading || contracts()) return;
    reading = true;
    setFailed(false);
    try { setContracts(await readPackageContracts()); }
    catch { setFailed(true); }
    finally { reading = false; }
  }
  const visible = () => contracts()?.filter(row =>
    !props.manifest || props.manifest.contributes.some(c => c.slot === row.slot));
  return <details class="ec-details package-compatibility" onToggle={event => {
    if (event.currentTarget.open) void load();
  }}>
    <summary>{props.manifest ? tr("Package compatibility") : tr("Supported extension APIs")}</summary>
    <Show when={failed()}><p role="alert">{tr("Could not read the supported APIs.")}{" "}
      <button type="button" class="btn small" onClick={() => void load()}>{tr("Retry")}</button>
    </p></Show>
    <Show when={contracts()}>
      <p>{tr("Each extension type has its own API version. A higher minor version in the same major supports earlier packages.")}</p>
      <For each={visible()}>{row =>
        <div>
          <strong>{name(row.slot)}</strong>{" "}<code dir="ltr">{row.slot}</code>
          <p>{props.manifest ? tr("Requires %1 or later. Available here %2.",
            version(row.slot, requiredMinor(props.manifest, row)), version(row.slot, row.minor))
            : tr("Available here %1", version(row.slot, row.minor))}</p>
          <Show when={!props.manifest}>
            <ul><For each={row.queries}>{item => <li>
              <code dir="ltr">{item.query}</code>{" "}{tr("since %1", version(row.slot, item.since))}
            </li>}</For></ul>
          </Show>
        </div>
      }</For>
    </Show>
  </details>;
}
