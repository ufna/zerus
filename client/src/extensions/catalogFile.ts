import { invoke } from "@tauri-apps/api/core";
import {
  checkPreview, validPackageId, validPackageLabel, validPublisherKey,
  type CatalogProof, type PackagePreview, type PackageSnapshot,
} from "./packages";
import { packageReference, validVersion, type ProfilePackage } from "./profilePackages";

export const MAX_CATALOG_BYTES = 256 << 10;
type Pin = { id: string; version: string; digest: string };
export type Withdrawal = Pin & { publisherKey?: string };
export type CatalogFileEntry = { text: string; item: PackagePreview; reference: ProfilePackage; proof?: CatalogProof };
export type CatalogFile = {
  namespace: string;
  publisherKey?: string;
  packages: readonly CatalogFileEntry[];
  withdrawn: readonly Withdrawal[];
};

type Preview = {
  schema: 1;
  kind: "zerus-extension-catalog";
  namespace: string;
  packages: PackagePreview[];
  withdrawn: Pin[];
};

function invalid(): never { throw new Error("Invalid extension catalog"); }

function exact(value: unknown, ...keys: string[]) {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

// Only a manifest goes back to the existing package writer. Check its
// display fields and reject any additional data in the IPC projection.
function entry(item: PackagePreview): CatalogFileEntry {
  if (!exact(item, "manifest", "digest")) invalid();
  const { manifest } = checkPreview(item);
  if (!exact(manifest, "schema", "id", "version", "requires", "contributes", "permissions") ||
      !exact(manifest.requires, "extensions", "features")) invalid();
  const ids = new Set<string>(), slots = new Set<string>(), queries = new Set<string>();
  const permissions: string[] = [];
  for (const c of manifest.contributes) {
    if (!exact(c, "id", "slot", "query", "scope", ...(c.query === "activity.groups/1" ? ["rules"] : [])) ||
        !validPackageLabel(c.id) || ids.has(c.id) || queries.has(c.query)) invalid();
    ids.add(c.id);
    slots.add(c.slot);
    queries.add(c.query);
    const capability = c.slot === "sessions.view/1" ? c.slot : c.query;
    permissions.push(capability.replace("/1", c.slot === "overview.metric/1" ? ".read/1" : ".render/1"));
  }
  const features = [...slots, ...queries];
  if (features.length !== manifest.requires.features.length || features.some((v, i) => v !== manifest.requires.features[i]) ||
      permissions.length !== manifest.permissions.length || permissions.some((v, i) => v !== manifest.permissions[i])) invalid();
  return { text: JSON.stringify(manifest), item, reference: packageReference(item) };
}

function project(raw: Preview, proof?: CatalogProof): CatalogFile {
  if (!exact(raw, "schema", "kind", "namespace", "packages", "withdrawn") ||
      raw.schema !== 1 || raw.kind !== "zerus-extension-catalog") invalid();
  const { namespace, packages, withdrawn } = raw;
  if (!validPackageLabel(namespace) || namespace === "studio" || namespace === "zerus" ||
      !Array.isArray(packages) || packages.length > 16 || !Array.isArray(withdrawn) || withdrawn.length > 32 ||
      !(packages.length || withdrawn.length)) invalid();

  const active = new Set<string>(), versions = new Set<string>(), digests = new Set<string>();
  function register({ id, version, digest }: Pin) {
    if (!validPackageId(id) || !id.startsWith(namespace + ".") || !validVersion(version) ||
        typeof digest !== "string" || !/^[a-f0-9]{64}$/.test(digest)) invalid();
    const key = id + "@" + version;
    if (versions.has(key) || digests.has(digest)) invalid();
    versions.add(key);
    digests.add(digest);
  }
  const listings: CatalogFileEntry[] = [];
  for (const item of packages) {
    const listing = entry(item);
    if (proof) listing.proof = proof;
    const { id } = listing.reference;
    if (active.has(id)) invalid();
    active.add(id);
    register(listing.reference);
    listings.push(listing);
  }
  for (const ref of withdrawn) {
    if (!exact(ref, "id", "version", "digest")) invalid();
    register(ref);
  }
  if (!proof) return { namespace, packages: listings, withdrawn };
  const publisherKey = proof.publicKey;
  return { namespace, publisherKey, packages: listings, withdrawn: withdrawn.map(ref => ({ ...ref, publisherKey })) };
}

export async function readCatalogFile(text: string, publicKey?: string): Promise<CatalogFile> {
  if (typeof text !== "string" || !text.length || text.length > MAX_CATALOG_BYTES ||
      new TextEncoder().encode(text).length > MAX_CATALOG_BYTES) invalid();
  if (publicKey !== undefined && !validPublisherKey(publicKey)) invalid();
  // Native validates the original bytes. A signature failure must never
  // retry as unsigned. All listings share one copy for native revalidation.
  try {
    if (publicKey === undefined) return project(await invoke<Preview>("extension_catalog_preview", { text }));
    const proof = Object.freeze({ text, publicKey });
    return project(await invoke<Preview>("extension_signed_catalog_preview", proof), proof);
  }
  catch { return invalid(); }
}

export function withdrawalMatches(
  ref: Withdrawal, item: PackagePreview & { publisherKey?: string }, installedPublisherKey = item.publisherKey,
): boolean {
  return installedPublisherKey === ref.publisherKey && item.manifest.id === ref.id &&
    item.manifest.version === ref.version && item.digest === ref.digest;
}

export function withdrawalState(ref: Withdrawal, snapshot: PackageSnapshot | undefined):
    "current" | "previous" | "absent" | "unknown" {
  if (!snapshot) return "unknown";
  const item = snapshot.packages.find(p => p.manifest.id === ref.id);
  if (item && withdrawalMatches(ref, item, item.publisherKey)) return "current";
  if (item?.previous && withdrawalMatches(ref, item.previous, item.publisherKey)) return "previous";
  return "absent";
}
