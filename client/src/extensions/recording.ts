import { createEffect, createSignal, onCleanup } from "solid-js";
import { flag, setSetting } from "../store/settings";
import { extensionEnabled, type ExtensionFor } from "./registry";

const id = "composer.recording" satisfies ExtensionFor<"composer.launcher">;
type VideoSupport = { available: boolean; reason: string | null };

// Only the idle launcher owns mode selection and the capability probe.
// It receives no session handle, recording, permission or delivery port.
export function recordingLauncher(probe: () => Promise<VideoSupport>) {
  const enabled = () => extensionEnabled(id);
  const video = () => flag("speech/video_mode");
  const [support, setSupport] = createSignal<VideoSupport>();
  const [changing, setChanging] = createSignal(false);
  createEffect(() => {
    if (!enabled()) return;
    let active = true;
    onCleanup(() => { active = false; setSupport(undefined); });
    void probe().then(value => { if (active) setSupport(value); }).catch(() => {});
  });
  async function switchMode(refresh: () => Promise<void>) {
    if (!enabled() || changing()) return;
    setChanging(true);
    try {
      await setSetting("speech/video_mode", !video());
      await refresh();
    } finally { setChanging(false); }
  }
  return { enabled, video, changing, support, switchMode };
}
