import { invoke } from "@tauri-apps/api/core";
import { tr } from "../i18n";
import { applyExtensionSettings, settings, settingsAvailable, text, type Settings } from "../store/settings";
import { defaultLaunchers, planCards } from "./layouts";
import { extensionOptions, optionIds, optionSupported } from "./options";
import { providerAdapters } from "./providerAdapters";
import { packages } from "./packages";
import { comparePackage, type ProfilePackage } from "./profilePackages";
import { extensionIds, extensions, featureSupported } from "./registry";
import {
  MAX_PROFILES, captureProfile, encodeProfiles, parseProfile, profileValues, readProfiles, type ExtensionProfile,
} from "./profiles";

// Older clients validate their whole library. Keep the two formats in
// separate settings. Never rewrite the other format to add or remove a row.
const legacy = "client/extensionProfiles";
const withPackages = "client/extensionProfilesWithPackages";
const libraryFor = (p: ExtensionProfile) => p.schema === 1 ? legacy : withPackages;

export function profileLibraries() {
  if (!settingsAvailable()) return;
  const first = readProfiles(text(legacy));
  const second = readProfiles(text(withPackages), 2);
  return { entries: [...(first ?? []), ...(second ?? [])], damaged: !first || !second };
}

export function savedProfiles(): readonly ExtensionProfile[] | undefined {
  const lists = profileLibraries();
  return lists?.damaged && !lists.entries.length ? undefined : lists?.entries;
}

const same = (a: ExtensionProfile, b: ExtensionProfile) => JSON.stringify(a) === JSON.stringify(b);

// Capture exactly what was selected. A concurrent update or disable must
// not silently substitute another package or drop the reference.
export function currentReferencesAvailable(selected: readonly ProfilePackage[]) {
  if (!selected.length) return true;
  const snapshot = packages.snapshot();
  return !packages.saving() && selected.every(item => comparePackage(item, snapshot).status === "ready");
}

export async function saveProfile(profile: ExtensionProfile, current = false): Promise<boolean> {
  const lists = profileLibraries();
  if (!lists || lists.damaged || lists.entries.length >= MAX_PROFILES ||
      lists.entries.some(p => p.name === profile.name.trim())) return false;
  const library = libraryFor(profile);
  const next = encodeProfiles([...lists.entries.filter(p => p.schema === profile.schema), profile], profile.schema);
  if (next === undefined) return false;
  // Both lists guard the shared name and capacity checks.
  const expected: Settings = { [legacy]: text(legacy), [withPackages]: text(withPackages) };
  if (current) {
    const selected = profile.schema === 2 ? profile.packages : [];
    if (!currentReferencesAvailable(selected)) return false;
    const active = captureProfile(profile.name, selected);
    if (!active || !same(active, profile)) return false;
    for (const key of Object.keys(profileValues(active))) expected[key] = settings[key];
  }
  return applyExtensionSettings(expected, { ...expected, [library]: next });
}

export async function removeProfile(profile: ExtensionProfile): Promise<boolean> {
  const library = libraryFor(profile);
  const saved = savedProfiles();
  if (!saved || !saved.some(item => same(item, profile))) return false;
  const next = encodeProfiles(saved.filter(item => item.schema === profile.schema && item.name !== profile.name), profile.schema);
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
    if (!featureSupported(id)) continue;
    const label = tr(extensions[id].label);
    add(extensions[id].slot === "analytics.tab" ? tr("%1 in Analytics", label) : label,
      enabled(before.extensions[id]), enabled(after.extensions[id]));
  }
  for (const id of defaultLaunchers) add(agent(id), visible(before.launchers[id]), visible(after.launchers[id]));
  for (const id of optionIds) {
    if (optionSupported(id)) add(tr(extensionOptions[id].label), enabled(before.options[id]), enabled(after.options[id]));
  }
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
    const library = libraryFor(profile);
    expected[library] = values[library] = text(library);
  }
  const changes = differences(current, profile);
  const stale = () => !settingsAvailable() || Object.keys(expected).some(key => settings[key] !== expected[key]);
  return {
    profile, changes, stale,
    apply: async () => changes.length > 0 && !stale() && applyExtensionSettings(expected, values),
  };
}
