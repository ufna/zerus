import { invoke } from "@tauri-apps/api/core";
import { tr } from "../i18n";
import { applyExtensionSettings, settings, settingsAvailable, text, type Settings } from "../store/settings";
import { defaultLaunchers, planCards } from "./layouts";
import { extensionOptions, optionIds } from "./options";
import { providerAdapters } from "./providerAdapters";
import { extensionIds, extensions } from "./registry";
import {
  captureProfile, encodeProfiles, parseProfile, profileValues, readProfiles, type ExtensionProfile,
} from "./profiles";

const library = "client/extensionProfiles";

export function savedProfiles(): readonly ExtensionProfile[] | undefined {
  return settingsAvailable() ? readProfiles(text(library)) : undefined;
}

const same = (a: ExtensionProfile, b: ExtensionProfile) => JSON.stringify(a) === JSON.stringify(b);

export async function saveProfile(profile: ExtensionProfile, current = false): Promise<boolean> {
  const saved = savedProfiles();
  if (!saved) return false;
  const next = encodeProfiles([...saved, profile]);
  if (next === undefined) return false;
  const expected: Settings = { [library]: text(library) };
  if (current) {
    const active = captureProfile(profile.name);
    if (!active || !same(active, profile)) return false;
    for (const key of Object.keys(profileValues(active))) expected[key] = settings[key];
  }
  return applyExtensionSettings(expected, { ...expected, [library]: next });
}

export async function removeProfile(profile: ExtensionProfile): Promise<boolean> {
  const saved = savedProfiles();
  if (!saved || !saved.some(item => same(item, profile))) return false;
  const next = encodeProfiles(saved.filter(item => item.name !== profile.name));
  return next !== undefined && applyExtensionSettings({ [library]: text(library) }, { [library]: next });
}

export async function exportProfileFile(profile: ExtensionProfile): Promise<boolean> {
  const saved = savedProfiles()?.find(item => same(item, profile));
  if (!saved) throw new Error("Missing extension profile");
  const content = JSON.stringify(saved, null, 2);
  if ("__TAURI_INTERNALS__" in window) return invoke<boolean>("save_extension_profile_file", { profile: content });
  const url = URL.createObjectURL(new Blob([content], { type: "application/json" }));
  try {
    const link = document.createElement("a");
    link.href = url;
    link.download = "zerus-extension-profile.json";
    link.click();
    return true;
  } finally {
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
}

interface Change { label: string; before: string; after: string }
export interface ProfileReview {
  profile: ExtensionProfile;
  changes: readonly Change[];
  stale(): boolean;
  apply(): Promise<boolean>;
}

function differences(before: ExtensionProfile, after: ExtensionProfile): Change[] {
  const changes: Change[] = [];
  const add = (label: string, a: string, b: string) => {
    if (a !== b) changes.push({ label, before: a, after: b });
  };
  const enabled = (v: boolean | number) => typeof v === "number" ? String(v) : v ? tr("Enabled") : tr("Disabled");
  const visible = (v: boolean) => v ? tr("Visible") : tr("Hidden");
  const agent = (id: string) => providerAdapters.find(p => p.launcher === id)!.label;
  for (const id of extensionIds) {
    const label = tr(extensions[id].label);
    add(extensions[id].slot === "analytics.tab" ? tr("%1 in Analytics", label) : label,
      enabled(before.extensions[id]), enabled(after.extensions[id]));
  }
  for (const id of defaultLaunchers) add(agent(id), visible(before.launchers[id]), visible(after.launchers[id]));
  for (const id of optionIds) add(tr(extensionOptions[id].label), enabled(before.options[id]), enabled(after.options[id]));
  const launch = (p: ExtensionProfile) => p.launcherOrder?.map(agent).join(", ") ?? tr("Computer account order");
  const plan = (p: ExtensionProfile) => p.planOrder.map(id => planCards[id].label()).join(", ");
  add(tr("Agent order in New session"), launch(before), launch(after));
  add(tr("Card order in Plan & agents"), plan(before), plan(after));
  const names = {
    machines: tr("Machines"), limits: tr("Account limits"), metrics: tr("Extension metrics"), sessions: tr("Sessions"),
  };
  const order = (p: ExtensionProfile) => p.overview.order.map(id => names[id]).join(", ");
  add(tr("Block order in Overview"), order(before), order(after));
  const width = (wide: boolean) => wide ? tr("Full width") : tr("Compact");
  for (const id of after.overview.order) {
    add(tr("Width of %1", names[id]), width(before.overview.wide[id]), width(after.overview.wide[id]));
    if (id === "metrics" || id === "sessions") {
      add(tr("%1 in Overview", names[id]), visible(!before.overview.hidden[id]), visible(!after.overview.hidden[id]));
    }
  }
  return changes;
}

export function reviewProfile(input: ExtensionProfile): ProfileReview | undefined {
  // Detach the review from editable inputs. Compare all raw preferences,
  // including the ones that did not need a change at review time.
  const profile = parseProfile(JSON.stringify(input));
  if (!profile || !settingsAvailable()) return;
  const current = captureProfile(profile.name);
  if (!current) return;
  const before = profileValues(current);
  const values = profileValues(profile);
  const expected: Settings = {};
  for (const key of Object.keys(values)) {
    expected[key] = settings[key];
    // Keep an untouched default, old valid layout or formatting intact.
    if (before[key] === values[key]) values[key] = expected[key];
  }
  if (savedProfiles()?.some(item => same(item, profile))) {
    expected[library] = values[library] = text(library);
  }
  const changes = differences(current, profile);
  const stale = () => !settingsAvailable() || Object.keys(expected).some(key => settings[key] !== expected[key]);
  return {
    profile, changes, stale,
    apply: async () => changes.length > 0 && !stale() && applyExtensionSettings(expected, values),
  };
}
