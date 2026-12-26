import { trNoop } from "../i18n";
import { DEFAULTS, settings, settingsAvailable, setSetting } from "../store/settings";
import { featureSupported, type ExtensionId } from "./registry";

// Device preferences belong to trusted client controls. Package manifests
// cannot declare a key, a control, or an allowed value.
type Option = {
  owner: ExtensionId | "local-packages";
  key: `client/extension${string}`;
  label: string;
} & ({ kind: "switch" } | { kind: "select"; choices: readonly number[] });

export const extensionOptions = {
  machineCards: {
    owner: "overview.machines", key: "client/extensionMachineCards",
    label: trNoop("Machine cards per page"), kind: "select", choices: [1, 2, 3],
  },
  limitPreview: {
    owner: "overview.account-limits", key: "client/extensionLimitPreview",
    label: trNoop("Accounts per preview page"), kind: "select", choices: [4, 8, 12],
  },
  tokenShortcut: {
    owner: "analytics.tokens", key: "client/extensionTokenShortcut",
    label: trNoop("Token usage shortcut in Accounts"), kind: "switch",
  },
  packageNotices: {
    owner: "local-packages", key: "client/extensionPackageNotices",
    label: trNoop("Local package notices"), kind: "switch",
  },
} as const satisfies Record<string, Option>;

export type OptionId = keyof typeof extensionOptions;
export const optionIds = Object.keys(extensionOptions) as readonly OptionId[];
export function optionSupported(id: OptionId) {
  const { owner } = extensionOptions[id];
  return owner === "local-packages" || featureSupported(owner);
}

type Value<Id extends OptionId> = {
  [K in OptionId]: (typeof extensionOptions)[K] extends { choices: readonly (infer N)[] } ? N : boolean
}[Id];

export function validExtensionOption<Id extends OptionId>(id: Id, value: unknown): value is Value<Id> {
  const option = extensionOptions[id];
  return option.kind === "switch" ? typeof value === "boolean" : option.choices.some(n => n === value);
}

export function extensionOption<Id extends OptionId>(id: Id): Value<Id> {
  const option = extensionOptions[id];
  const value = settingsAvailable() ? settings[option.key] : option.kind === "switch" ? false : undefined;
  return validExtensionOption(id, value) ? value : DEFAULTS[option.key] as Value<Id>;
}

export function setExtensionOption<Id extends OptionId>(id: Id, value: Value<NoInfer<Id>>) {
  return optionSupported(id) && settingsAvailable() && validExtensionOption(id, value)
    ? setSetting(extensionOptions[id].key, value) : Promise.resolve(false);
}
