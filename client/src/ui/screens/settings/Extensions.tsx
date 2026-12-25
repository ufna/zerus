import { For, Show, createSignal } from "solid-js";
import {
  extensionEnabled, extensionIds, extensions, extensionsReady, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Group, SectionHead, ToggleRow } from "./ui";
import { LocalPackages } from "./ExtensionPackages";

// Group metadata only. Registering another contribution in a slot puts it
// beside related controls without loading the contribution for discovery.
const workspace = trNoop("Workspace"), sessions = trNoop("Sessions");
const activity = trNoop("Activity"), tasks = trNoop("Tasks and Teams");
const groups = {
  "overview.block": workspace, "workspace.page": workspace, "analytics.tab": trNoop("Analytics"),
  "session.tab": sessions, "composer.launcher": sessions,
  "activity.reply": activity, "activity.history": activity, "activity.tasks": activity,
  "tasks.attachment": tasks, "teams.phase": tasks,
} satisfies Record<(typeof extensions)[ExtensionId]["slot"], string>;
const sections = [...new Set(Object.values(groups))].map(title => ({
  title, ids: extensionIds.filter(id => groups[extensions[id].slot] === title),
}));

function ExtensionSetting(props: { id: ExtensionId }) {
  const [saving, setSaving] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  async function change(on: boolean) {
    setSaving(true);
    setFailed(false);
    try {
      setFailed(!await setExtensionEnabled(props.id, on));
    } finally {
      setSaving(false);
    }
  }
  return (
    <div class="extension-setting" data-setting={props.id}>
      <ToggleRow label={extensions[props.id].label} hint={extensions[props.id].hint}
        checked={extensionEnabled(props.id)} disabled={!settingsAvailable() || saving()} onChange={change} />
      <Show when={failed()}><p class="set-foot" role="alert">{tr("Could not save this extension setting. Try again.")}</p></Show>
    </div>
  );
}

export function ExtensionsSection() {
  return (
    <>
      <SectionHead title={trNoop("Extensions")}
        intro={tr("Choose built-in features or add local packages on this device.")} />
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Extensions are inactive until Zerus can read them on startup.")}</p>
      </Show>
      <LocalPackages />
      <For each={sections}>{section => <Group title={section.title}>
        <For each={section.ids}>{id => <ExtensionSetting id={id} />}</For>
      </Group>}</For>
    </>
  );
}
