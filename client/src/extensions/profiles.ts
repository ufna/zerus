import { flag, settingsAvailable, text, type Settings } from "../store/settings";
import { defaultLaunchers, defaultPlan, launcherOrder, planOrder, type PlanPart } from "./layouts";
import { extensionOption, extensionOptions, optionIds, optionSupported, validExtensionOption, type OptionId } from "./options";
import { readLayout, type OverviewPart } from "./overviewLayout";
import { normalizePackages, type ProfilePackage } from "./profilePackages";
import { launcherVisible, type LauncherId } from "./providerVisibility";
import { portableProfileIds, profileExtensionIds, featureSupported, type ProfileExtensionId } from "./registry";

export const MAX_PROFILE_BYTES = 8192;
export const MAX_PACKAGE_PROFILE_BYTES = 16384;
export const MAX_PROFILES = 12;
export const MAX_PROFILE_NAME_LENGTH = 64;
const maxListBytes = 128 * 1024;
const overviewParts = readLayout("").order;
const hideable = ["metrics", "sessions"] as const;

interface Preferences {
  name: string;
  extensions: Record<ProfileExtensionId, boolean>;
  launchers: Record<LauncherId, boolean>;
  options: { [Id in OptionId]: ReturnType<typeof extensionOption<Id>> };
  // null preserves native account ordering, including interleaved providers.
  launcherOrder: readonly LauncherId[] | null;
  planOrder: readonly PlanPart[];
  overview: ReturnType<typeof readLayout>;
}

export type ExtensionProfile = Preferences & (
  | { schema: 1 }
  | { schema: 2; packages: readonly ProfilePackage[] }
);
type Schema = ExtensionProfile["schema"];
const profileLimit = (schema: Schema) => schema === 1 ? MAX_PROFILE_BYTES : MAX_PACKAGE_PROFILE_BYTES;

export function validProfileName(name: string): boolean {
  if (typeof name !== "string" || /[\p{Cc}\p{Cs}\p{Bidi_Control}\u2028\u2029]/u.test(name)) return false;
  const trimmed = name.trim();
  return trimmed.length <= 2 * MAX_PROFILE_NAME_LENGTH && [...trimmed].length <= MAX_PROFILE_NAME_LENGTH &&
    /[^\s\p{Default_Ignorable_Code_Point}]/u.test(trimmed);
}

const bounded = (value: string, limit: number) =>
  value.length <= limit && new TextEncoder().encode(value).length <= limit;

function decode(value: string, library?: Schema): unknown {
  if (typeof value !== "string" || !bounded(value, library ? maxListBytes : MAX_PACKAGE_PROFILE_BYTES)) return;
  try {
    const data: unknown = JSON.parse(value);
    // JSON.parse checks the grammar but discards earlier duplicate fields.
    // Scan complete strings so braces and colons in names stay literal, and
    // decode each key so escaped spellings cannot shadow a reviewed field.
    const objects: { keys: Set<string>; start: number }[] = [];
    for (const token of value.matchAll(/"(?:\\.|[^"\\])*"\s*:?|[{}]/g)) {
      const raw = token[0];
      if (raw === "{") {
        if (objects.length >= 4) return; // list → profile → overview → wide/hidden
        objects.push({ keys: new Set(), start: token.index });
      } else if (raw === "}") {
        const { start } = objects.pop()!;
        if (library && objects.length === 1 && !bounded(value.slice(start, token.index + 1), profileLimit(library))) return;
      } else if (raw.endsWith(":")) {
        const key: string = JSON.parse(raw.slice(0, -1));
        const { keys } = objects[objects.length - 1];
        if (keys.has(key)) return;
        keys.add(key);
      }
    }
    return data;
  } catch { return undefined; }
}

function exact(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  return typeof value === "object" && !!value && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(id => Object.hasOwn(value, id));
}

function collect<Id extends string, T>(ids: readonly Id[], read: (id: Id) => T): Record<Id, T> {
  return Object.fromEntries(ids.map(id => [id, read(id)])) as Record<Id, T>;
}

function switches<Id extends string>(value: unknown, ids: readonly Id[]) {
  if (!exact(value, ids) || !ids.every(id => typeof value[id] === "boolean")) return;
  return collect(ids, id => value[id] as boolean);
}

function permutation<Id extends string>(value: unknown, ids: readonly Id[]): readonly Id[] | undefined {
  if (Array.isArray(value) && value.length === ids.length && ids.every(id => value.includes(id))) return [...value];
}

const fields = ["schema", "name", "extensions", "launchers", "options", "launcherOrder", "planOrder", "overview"];
// Rebuild every object in host order. Import requires a complete current
// inventory, even when the local preference readers could fill in defaults.
function normalize(value: unknown): ExtensionProfile | undefined {
  const schema = value && typeof value === "object" && "schema" in value ? value.schema : undefined;
  if ((schema !== 1 && schema !== 2) || !exact(value, schema === 1 ? fields : [...fields, "packages"]) ||
      typeof value.name !== "string" || !validProfileName(value.name)) return;
  const { options, overview } = value;
  if (!exact(options, optionIds) || !optionIds.every(id => validExtensionOption(id, options[id])) ||
      !exact(overview, ["order", "wide", "hidden"])) return;
  const extensions = switches(value.extensions, portableProfileIds);
  const launchers = switches(value.launchers, defaultLaunchers);
  const launch = value.launcherOrder === null ? null : permutation(value.launcherOrder, defaultLaunchers);
  const plan = permutation(value.planOrder, defaultPlan);
  const order = permutation(overview.order, overviewParts);
  const wide = switches<OverviewPart>(overview.wide, overviewParts);
  const hidden = switches(overview.hidden, hideable);
  if (!extensions || !launchers || launch === undefined || !plan || !order || !wide || !hidden) return;
  const preferences = {
    name: value.name.trim(), extensions, launchers,
    options: collect(optionIds, id => options[id]) as ExtensionProfile["options"],
    launcherOrder: launch, planOrder: plan, overview: { order, wide, hidden },
  };
  if (schema === 1) return { schema, ...preferences };
  const packages = normalizePackages(value.packages);
  if (packages) return { schema, ...preferences, packages };
}

export function captureProfile(name: string, packages: readonly ProfilePackage[] = []): ExtensionProfile | undefined {
  if (!settingsAvailable() || !Array.isArray(packages)) return;
  return normalize({
    ...(packages.length ? { schema: 2, packages } : { schema: 1 }), name,
    // Export saved choices, including features that cannot run in this build.
    extensions: collect(portableProfileIds, id => flag("extensions/" + id)),
    launchers: collect(defaultLaunchers, launcherVisible),
    options: collect(optionIds, extensionOption),
    launcherOrder: launcherOrder() ?? null, planOrder: planOrder(),
    overview: readLayout(text("client/overviewLayout")),
  });
}

export function parseProfile(value: string): ExtensionProfile | undefined {
  const profile = normalize(decode(value));
  if (profile && (profile.schema === 2 || bounded(value, MAX_PROFILE_BYTES))) return profile;
}

// Only the host can select a settings key. A profile carries preferences,
// never package state, grants, device IDs or account configuration.
export function profileValues(profile: ExtensionProfile): Settings {
  const values: Settings = {};
  for (const id of profileExtensionIds) {
    if (featureSupported(id)) values["extensions/" + id] = profile.extensions[id];
  }
  for (const id of defaultLaunchers) values["client/launcher/" + id] = profile.launchers[id];
  for (const id of optionIds) {
    if (optionSupported(id)) values[extensionOptions[id].key] = profile.options[id];
  }
  values["client/launcherOrder"] = profile.launcherOrder === null ? "" : JSON.stringify({ version: 1, order: profile.launcherOrder });
  values["client/planOrder"] = JSON.stringify({ version: 1, order: profile.planOrder });
  values["client/overviewLayout"] = JSON.stringify({ version: 1, ...profile.overview });
  return values;
}

function normalizedList(input: unknown, schema: Schema): ExtensionProfile[] | undefined {
  if (!Array.isArray(input) || input.length > MAX_PROFILES) return;
  const profiles: ExtensionProfile[] = [];
  for (const item of input) {
    const profile = normalize(item);
    if (profile?.schema !== schema || profiles.some(other => other.name === profile.name)) return;
    profiles.push(profile);
  }
  return profiles;
}

export function readProfiles(value: string, schema: Schema = 1): ExtensionProfile[] | undefined {
  if (schema !== 1 && schema !== 2) return;
  if (value === "") return [];
  const data = decode(value, schema);
  if (exact(data, ["schema", "profiles"]) && data.schema === schema) return normalizedList(data.profiles, schema);
}

export function encodeProfiles(profiles: readonly ExtensionProfile[], schema: Schema = 1): string | undefined {
  if (schema !== 1 && schema !== 2) return;
  const clean = normalizedList(profiles, schema);
  if (!clean || !clean.every(profile => bounded(JSON.stringify(profile), profileLimit(schema)))) return;
  const value = JSON.stringify({ schema, profiles: clean });
  return bounded(value, maxListBytes) ? value : undefined;
}
