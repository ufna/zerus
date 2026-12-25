import { trNoop } from "../i18n";
import { flag, setSetting, settingsAvailable, settingsLoaded } from "../store/settings";

// Only trusted, built-in client contributions. Keep the metadata inert so
// Settings and search never import a report, parser or worker to list it.
export const extensions = {
  "analytics.tokens": {
    slot: "analytics.tab",
    label: trNoop("Token usage"),
    hint: trNoop("Show the Tokens tab in Analytics and the shortcut in Accounts. Turning it off keeps collection and history unchanged."),
  },
  "activity.reply-media": {
    slot: "activity.reply",
    label: trNoop("Media previews in replies"),
    hint: trNoop("Preview images and videos linked in agent replies. Attachments and tool results stay available."),
  },
} as const;

export type ExtensionId = keyof typeof extensions;
type Slot = (typeof extensions)[ExtensionId]["slot"];
export type ExtensionFor<S extends Slot> = {
  [K in ExtensionId]: (typeof extensions)[K]["slot"] extends S ? K : never
}[ExtensionId];
export const extensionIds = Object.keys(extensions) as readonly ExtensionId[];

// Wait for the device's preferences before mounting default-on features.
// In particular, a disabled report must not briefly start a worker at boot.
export const extensionsReady = () => settingsLoaded();
export const extensionEnabled = (id: ExtensionId) => settingsAvailable() && flag(`extensions/${id}`);
export const setExtensionEnabled = (id: ExtensionId, enabled: boolean) =>
  settingsAvailable() ? setSetting(`extensions/${id}`, enabled) : Promise.resolve(false);
