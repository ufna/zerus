import { invoke } from "@tauri-apps/api/core";
import type { CatalogPackage } from "./extensionCatalog";
import {
  checkPreview, validPackageId, validPackageLabel, validPublisherKey, validPublisherSequence,
  type CatalogProof, type InstalledPackage, type PackagePreview, type PackageSnapshot, type RepositoryProof,
} from "./packages";
import { matchesPackage, packageReference, validVersion, type ProfilePackage } from "./profilePackages";

export const MAX_CATALOG_BYTES = 256 << 10;
type Pin = { id: string; version: string; digest: string };
export type CatalogEdition = { sequence: number; issuedAt: number; expiresAt: number; nextKey?: string };
export type Withdrawal = Pin & { publisherKey?: string; edition?: CatalogEdition };
export type CatalogFileEntry = {
  text: string;
  item: PackagePreview;
  reference: ProfilePackage;
  proof?: CatalogProof;
  edition?: CatalogEdition;
};
export type CatalogFile = {
  namespace: string;
  publisherKey?: string;
  edition?: CatalogEdition;
  packages: readonly CatalogFileEntry[];
  withdrawn: readonly Withdrawal[];
} & ({ repository?: never; repositoryProof?: never } | { repository: true; repositoryProof: RepositoryProof });

type Preview = {
  schema: 1;
  kind: "zerus-extension-catalog";
  namespace: string;
  edition?: CatalogEdition;
  packages: PackagePreview[];
  withdrawn: Pin[];
};

function invalid(): never { throw new Error("Invalid extension catalog"); }

function exact(value: unknown, ...keys: string[]) {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

// Native checks time at verification and again at the actual write.
function checkedEdition(value: CatalogEdition | undefined, publisherKey: string): CatalogEdition {
  if (!value) invalid();
  const handover = Object.hasOwn(value, "nextKey");
  if (!exact(value, "sequence", "issuedAt", "expiresAt", ...(handover ? ["nextKey"] : []))) invalid();
  const { sequence, issuedAt, expiresAt, nextKey } = value;
  if (!validPublisherSequence(sequence) || !Number.isSafeInteger(issuedAt) || !Number.isSafeInteger(expiresAt) ||
      issuedAt < 1 || expiresAt > 253_402_300_799 || expiresAt <= issuedAt || expiresAt - issuedAt > 30 * 86400 ||
      (handover && (!validPublisherKey(nextKey) || nextKey === publisherKey))) invalid();
  return Object.freeze({ ...value });
}

// The package text contains only the checked manifest. The writer
// receives a signed catalog separately when it needs to recheck a proof.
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
  const numbered = !!proof && !!raw && Object.hasOwn(raw, "edition");
  if (!exact(raw, "schema", "kind", "namespace", "packages", "withdrawn", ...(numbered ? ["edition"] : [])) ||
      raw.schema !== 1 || raw.kind !== "zerus-extension-catalog") invalid();
  const edition = numbered ? checkedEdition(raw.edition, proof.publicKey) : undefined;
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
    if (edition) listing.edition = edition;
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
  const binding = { publisherKey: proof.publicKey, ...(edition && { edition }) };
  return { namespace, ...binding, packages: listings, withdrawn: withdrawn.map(ref => ({ ...ref, ...binding })) };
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
  } catch (reason) {
    if (publicKey !== undefined && reason === "expired") throw reason;
    return invalid();
  }
}

export type SavedRepository = { source: string; lastAccepted: number };
const validSource = (v: unknown): v is string => typeof v === "string" && /^[0-9a-f]{64}$/.test(v);

async function repositoryCommand<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try { return await (args ? invoke<T>(command, args) : invoke<T>(command)); }
  catch (reason) {
    if (typeof reason === "string" &&
        ["metadata", "publisher", "limits", "delegation", "download", "storage", "busy", "expired", "changed"]
          .includes(reason)) throw reason;
    throw "unavailable";
  }
}

function savedRepository(raw: SavedRepository): SavedRepository {
  if (!exact(raw, "source", "lastAccepted") || !validSource(raw.source) || !validPublisherSequence(raw.lastAccepted))
    throw "storage";
  return Object.freeze({ source: raw.source, lastAccepted: raw.lastAccepted });
}

export async function repositoryStatus(): Promise<SavedRepository | null> {
  const raw = await repositoryCommand<SavedRepository | null>("extension_repository_status");
  return raw === null ? null : savedRepository(raw);
}

export async function rememberRepository(file: CatalogFile): Promise<SavedRepository> {
  if (!file.repository || file.repositoryProof.repositorySaved || !file.edition) throw "changed";
  const { repositorySource: source, text } = file.repositoryProof;
  const result = savedRepository(await repositoryCommand("extension_repository_remember", { source, text }));
  if (result.source !== source || result.lastAccepted !== file.edition.sequence) throw "changed";
  return result;
}

export async function forgetRepository(saved: SavedRepository): Promise<void> {
  const { source, lastAccepted } = savedRepository(saved);
  const result = await repositoryCommand("extension_repository_forget", { source, lastAccepted });
  if (result !== null && result !== undefined) throw "storage";
}

// Only this native source can attach a repository check to a mutation.
// Pasted catalogs have no way to supply that marker or choose an endpoint.
export async function readRepositoryCatalog(current: () => boolean = () => true): Promise<CatalogFile> {
  const raw = await repositoryCommand<{ text: string; publicKey: string; source: string; saved: boolean }>(
    "extension_repository_preview",
  );
  if (!current()) throw "unavailable";
  if (!exact(raw, "text", "publicKey", "source", "saved") || !validPublisherKey(raw.publicKey) ||
      typeof raw.text !== "string" || !validSource(raw.source) || typeof raw.saved !== "boolean")
    throw "publisher";
  const { text, publicKey, source, saved } = raw;
  const file = await readCatalogFile(text, publicKey).catch(reason => {
    throw reason === "expired" ? "expired" : "publisher";
  });
  if (!current()) throw "unavailable";
  if (file.namespace !== "orbit" || !file.edition || file.edition.nextKey) throw "publisher";
  const now = Date.now() / 1000;
  if (now < file.edition.issuedAt || now >= file.edition.expiresAt) throw "expired";
  const proof = Object.freeze({ text, publicKey, repository: true as const, repositorySource: source, repositorySaved: saved });
  return { ...file, repository: true, repositoryProof: proof, packages: file.packages.map(listing => ({ ...listing, proof })) };
}

export function catalogBlockReason(
  entry: CatalogFileEntry | CatalogPackage, installed?: InstalledPackage,
): "key" | "sequence" | "handover" | undefined {
  const file = "kind" in entry ? undefined : entry;
  const edition = file?.edition;
  if (!installed) return edition?.nextKey ? "handover" : undefined;
  if (installed.publisherKey !== file?.proof?.publicKey) return "key";
  const floor = installed.publisherSequence;
  if (floor === undefined) return;
  if (!edition || edition.sequence < floor) return "sequence";
  // An exact copy can be enabled without replacing it or changing its key.
  if (edition.sequence === floor && (edition.nextKey || !matchesPackage(entry.reference, installed))) return "sequence";
}

// An advisory from the installed edition can still apply, but an update
// must advance it. During a handover only the signing key owns advisories.
export function withdrawalMatches(
  ref: Withdrawal, item: PackagePreview & Pick<InstalledPackage, "publisherKey" | "publisherSequence">,
  installedPublisherKey = item.publisherKey, publisherSequence = item.publisherSequence,
): boolean {
  return installedPublisherKey === ref.publisherKey &&
    (publisherSequence === undefined || (!!ref.edition && ref.edition.sequence >= publisherSequence)) &&
    item.manifest.id === ref.id && item.manifest.version === ref.version && item.digest === ref.digest;
}

export function withdrawalState(ref: Withdrawal, snapshot: PackageSnapshot | undefined):
    "current" | "previous" | "absent" | "unknown" {
  if (!snapshot) return "unknown";
  const item = snapshot.packages.find(p => p.manifest.id === ref.id);
  if (item && withdrawalMatches(ref, item)) return "current";
  if (item?.previous && withdrawalMatches(ref, item.previous, item.publisherKey, item.publisherSequence)) return "previous";
  return "absent";
}
