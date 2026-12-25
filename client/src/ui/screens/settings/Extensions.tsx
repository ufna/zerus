import { For, Show, createSignal } from "solid-js";
import {
  extensionEnabled, extensionIds, extensions, extensionsReady, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Group, SectionHead, ToggleRow } from "./ui";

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
    <Group anchor={props.id}>
      <ToggleRow label={extensions[props.id].label} hint={extensions[props.id].hint}
        checked={extensionEnabled(props.id)} disabled={!settingsAvailable() || saving()} onChange={change} />
      <Show when={failed()}><p class="set-foot" role="alert">{tr("Could not save this extension setting. Try again.")}</p></Show>
    </Group>
  );
}

export function ExtensionsSection() {
  return (
    <>
      <SectionHead title={trNoop("Extensions")}
        intro={tr("Choose which built-in features to use on this device. Changes take effect immediately.")} />
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Extensions are inactive until Zerus can read them on startup.")}</p>
      </Show>
      <For each={extensionIds}>{id => <ExtensionSetting id={id} />}</For>
    </>
  );
}
