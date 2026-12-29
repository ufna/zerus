import { invoke } from "@tauri-apps/api/core";
import { MAX_PACKAGE_BYTES, isSlotMismatch, packages, type SlotMismatch, type PackageManifest, type PackagePreview } from "./packages";
import { savedProfiles } from "./profileManager";
import { matchesPackage, MAX_PROFILE_PACKAGES } from "./profilePackages";
import { MAX_PACKAGE_PROFILE_BYTES, parseProfile, type ExtensionProfile } from "./profiles";

export const MAX_KIT_BYTES = 1024 * 1024;
const kind = "zerus.extension-kit";
type KitProfile = ExtensionProfile & { schema: 2 };
type KitItem = { text: string; item: PackagePreview };
export type ExtensionKit = { profile: KitProfile; items: ReadonlyMap<string, KitItem> };

export class KitPackageError extends Error {
  constructor(readonly id: string, readonly mismatch?: SlotMismatch) {
    super("Package does not match the extension kit");
  }
}

const invalid = () => new Error("Invalid extension kit");
const fits = (value: string, limit: number) =>
  value.length <= limit && new TextEncoder().encode(value).length <= limit;

// Do not forward syntax errors that can quote arbitrary file contents.
function decode(text: string) {
  try { return JSON.parse(text); }
  catch { throw invalid(); }
}

// Preserve raw objects for the two authoritative parsers. Re-encoding a
// parsed value would hide duplicate keys, numeric spellings and byte counts.
// Bound nesting before JSON.parse. The deepest schema 1 arrays are
// packages[].contributes[].widget.views[].rows[].count and .of.
function sections(text: string) {
  if (typeof text !== "string" || !fits(text, MAX_KIT_BYTES)) throw invalid();
  const stack: { start: number; keys?: Set<string> }[] = [];
  let field = "", profile = "";
  const manifests: string[] = [];
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === '"') {
      const start = i;
      while (++i < text.length && text[i] !== '"') if (text[i] === "\\") i++;
      let next = i + 1;
      while (next < text.length && /\s/.test(text[next])) next++;
      if (text[next] !== ":") continue;
      const key: string = decode(text.slice(start, i + 1));
      const keys = stack.at(-1)?.keys;
      if (!keys || keys.has(key)) throw invalid();
      keys.add(key);
      if (stack.length === 1) field = key;
    } else if (c === "{" || c === "[") {
      if (stack.length >= 11) throw invalid();
      stack.push({ start: i, keys: c === "{" ? new Set() : undefined });
    } else if (c === "}" || c === "]") {
      const frame = stack.pop();
      if (!frame) throw invalid();
      if (c === "}" && field === "profile" && stack.length === 1) profile = text.slice(frame.start, i + 1);
      if (c === "}" && field === "packages" && stack.length === 2) {
        if (manifests.length >= MAX_PROFILE_PACKAGES) throw invalid();
        manifests.push(text.slice(frame.start, i + 1));
      }
    }
  }

  // Check the whole JSON grammar, including separators between raw objects.
  const data = decode(text);
  if (data?.schema !== 1 || data.kind !== kind || Object.keys(data).length !== 4 ||
      !fits(profile, MAX_PACKAGE_PROFILE_BYTES) || !Array.isArray(data.packages) ||
      manifests.length !== data.packages.length) throw invalid();
  const parsed = parseProfile(profile);
  if (parsed?.schema !== 2 || parsed.packages.length !== manifests.length) throw invalid();
  for (const [i, pin] of parsed.packages.entries()) {
    if (!fits(manifests[i], MAX_PACKAGE_BYTES) || data.packages[i]?.id !== pin.id) throw new KitPackageError(pin.id);
  }
  return { profile: parsed, manifests };
}

export async function readExtensionKit(text: string): Promise<ExtensionKit> {
  const { profile, manifests } = sections(text);
  const items = new Map<string, KitItem>();
  // The native validator rejects unknown fields and checks the manifest
  // against the host contract. Stop at the first failure.
  for (const [i, pin] of profile.packages.entries()) {
    const raw = manifests[i];
    try {
      const item = await packages.preview(raw);
      if (!matchesPackage(pin, item)) throw invalid();
      items.set(pin.id, { text: raw, item });
    } catch (reason) {
      throw new KitPackageError(pin.id, isSlotMismatch(reason) ? reason : undefined);
    }
  }
  return { profile, items };
}

function selection(profile: ExtensionProfile) {
  if (profile.schema !== 2 || !profile.packages.length || profile.packages.length > MAX_PROFILE_PACKAGES ||
      packages.saving()) return;
  const snapshot = packages.snapshot();
  if (!snapshot) return;
  const manifests: PackageManifest[] = [];
  for (const pin of profile.packages) {
    const installed = snapshot.packages.find(item => matchesPackage(pin, item));
    if (!installed || installed.incompatible || installed.publisherKey) return;
    manifests.push(installed.manifest);
  }
  return { revision: snapshot.revision, manifests };
}

export function canExportKit(profile: ExtensionProfile): boolean {
  return !!selection(profile);
}

export function needsSignedCatalog(profile: ExtensionProfile): boolean {
  const snapshot = packages.snapshot();
  return profile.schema === 2 && profile.packages.some(pin =>
    snapshot?.packages.some(item => item.publisherKey && item.manifest.id === pin.id));
}

export async function exportKitFile(profile: ExtensionProfile): Promise<boolean> {
  const content = JSON.stringify(profile);
  const saved = savedProfiles()?.find(item => JSON.stringify(item) === content);
  const selected = saved && selection(saved);
  if (!selected) throw new Error("Missing extension profile or packages");
  if ("__TAURI_INTERNALS__" in window) {
    return invoke<boolean>("save_extension_kit_file", { profile: content, revision: selected.revision });
  }

  const text = JSON.stringify({ schema: 1, kind, profile: saved, packages: selected.manifests });
  sections(text);
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  try {
    const link = document.createElement("a");
    link.href = url;
    link.download = "zerus-extension-kit.json";
    link.click();
    return true;
  } finally {
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
}
