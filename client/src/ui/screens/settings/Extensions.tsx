import { For, Show, createSignal } from "solid-js";
import {
  extensionOption, extensionOptions, optionIds, setExtensionOption, type OptionId,
} from "../../../extensions/options";
import {
  extensionEnabled, extensionIds, extensions, extensionsReady, setExtensionEnabled, type ExtensionId,
} from "../../../extensions/registry";
import { tr, trNoop } from "../../../i18n";
import { settingsAvailable } from "../../../store/settings";
import { Group, Row, SectionHead, Select, ToggleRow } from "./ui";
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

export function ExtensionsSection() {
  return (
    <>
      <SectionHead title={trNoop("Extensions")}
        intro={tr("Choose built-in features or add local packages on this device.")} />
      <Show when={extensionsReady() && !settingsAvailable()}>
        <p class="set-foot" role="alert">{tr("Could not load preferences. Extensions are inactive until Zerus can read them on startup.")}</p>
      </Show>
      <LocalPackages><Options owner="local-packages" /></LocalPackages>
      <For each={sections}>{section => <Group title={section.title}>
        <For each={section.ids}>{id => <ExtensionSetting id={id} />}</For>
      </Group>}</For>
    </>
  );
}
