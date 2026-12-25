import { settings, settingsAvailable, setSetting } from "../store/settings";
import { providerPresentation, type ProviderId } from "./providerPresentation";

export type LauncherId = ProviderId | "grok";

// Only exact command IDs can launch. In particular, "deepseek" is a badge
// alias for dsh, and Grok is a dedicated Cursor account, never a command.
export function launcherOf(provider: string, accountId: string): LauncherId | undefined {
  const command = providerPresentation(provider)?.id;
  if (command !== provider) return undefined;
  return command === "cursor" && accountId === "native-grok" ? "grok" : command;
}

const known = (id: LauncherId) => id === "grok" || launcherOf(id, "") !== undefined;
const key = (id: LauncherId) => `client/launcher/${id}`;

// Visibility is only a preference for New session. Without a readable
// setting, preserve every launcher the host would ordinarily offer.
export function launcherVisible(id: LauncherId): boolean {
  return !settingsAvailable() || !known(id) || settings[key(id)] !== false;
}

export function setLauncherVisible(id: LauncherId, on: boolean): Promise<boolean> {
  return settingsAvailable() && known(id) && typeof on === "boolean"
    ? setSetting(key(id), on) : Promise.resolve(false);
}
