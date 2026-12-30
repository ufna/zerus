import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatActionBusy } from "./action-busy";
import { tr } from "./i18n";

export const inTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export function actionInvoke<T>(command: string, args: Record<string, unknown>): Promise<T> {
  return invoke<T>(command, args).catch((error: unknown) => { throw formatActionBusy(error, tr) ?? error; });
}

/** What the browser build shows instead of the screen reads. */
export const DESKTOP_ONLY = "Reads need the desktop app.";
export const DESKTOP_ACTIONS = "Actions need the desktop app.";
export const desktop = <T>(command: string, args: Record<string, unknown>): Promise<T> =>
  inTauri() ? actionInvoke<T>(command, args) : Promise.reject(DESKTOP_ACTIONS);

/** Listens to `name`; resolves with the stop once the listener is registered. */
export function onEvent<T>(name: string, listener: (payload: T) => void): Promise<() => void> {
  if (!inTauri()) return Promise.resolve(() => {});
  return listen<T>(name, (event) => listener(event.payload));
}
