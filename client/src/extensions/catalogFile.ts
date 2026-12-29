import { invoke } from "@tauri-apps/api/core";
import { sourceAttempt } from "./diagnostics";
import type { ManagedConfig } from "./managedSource";
import type { CatalogPackage } from "./extensionCatalog";
import {
  checkPreview, isSlotMismatch, validPackageId, validPackageLabel, validPublisherKey,
  validPublisherSequence, type CatalogProof, type InstalledPackage, type PackagePreview, type PackageSnapshot,
  type RepositoryProof, type SlotMismatch,
} from "./packages";
import { matchesPackage, packageReference, validVersion, type ProfilePackage } from "./profilePackages";

export const MAX_CATALOG_BYTES = 256 << 10;
type Pin = { id: string; version: string; digest: string };
export type CatalogEdition = { sequence: number; issuedAt: number; expiresAt: number; nextKey?: string };
export type Withdrawal = Pin & { publisherKey?: string; edition?: CatalogEdition };
export type UnavailablePackage = Pin & SlotMismatch;
export type CatalogFileEntry = {
  text: string;
  item: PackagePreview;
  reference: ProfilePackage;
  proof?: CatalogProof;
  edition?: CatalogEdition;
};
export type CatalogFile = {
  // Presentation only. Set by the explicit example actions, never from JSON.
  example?: true;
  managedAddress?: string;
  release?: Readonly<{ commit: string; digest: string }>;
  namespace: string;
  publisherKey?: string;
  edition?: CatalogEdition;
  packages: readonly CatalogFileEntry[];
  unavailable?: readonly UnavailablePackage[];
  withdrawn: readonly Withdrawal[];
  withdrawalProof?: CatalogProof;
} & ({ repository?: never; repositoryProof?: never; repositoryRevision?: never } |
     { repository: true; repositoryProof: RepositoryProof; repositoryRevision: string });

type Preview = {
  schema: 1;
  kind: "zerus-extension-catalog";
  namespace: string;
  edition?: CatalogEdition;
  packages: PackagePreview[];
  unavailable?: UnavailablePackage[];
  withdrawn: Pin[];
};

function invalid(): never { throw new Error("Invalid extension catalog"); }

function exact(value: unknown, ...keys: string[]) {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

export function validEditionWindow(issuedAt: number, expiresAt: number) {
  return Number.isSafeInteger(issuedAt) && Number.isSafeInteger(expiresAt) &&
    issuedAt >= 1 && expiresAt <= 253_402_300_799 && expiresAt > issuedAt && expiresAt - issuedAt <= 30 * 86400;
}

// Native checks time at verification and again at the actual write.
function checkedEdition(value: CatalogEdition | undefined, publisherKey: string): CatalogEdition {
  if (!value) invalid();
  const handover = Object.hasOwn(value, "nextKey");
  if (!exact(value, "sequence", "issuedAt", "expiresAt", ...(handover ? ["nextKey"] : []))) invalid();
  const { sequence, issuedAt, expiresAt, nextKey } = value;
  if (!validPublisherSequence(sequence) || !validEditionWindow(issuedAt, expiresAt) ||
      (handover && (!validPublisherKey(nextKey) || nextKey === publisherKey))) invalid();
  return Object.freeze({ ...value });
}

// The package text contains only the checked manifest. The writer
// receives a signed catalog separately when it needs to recheck a proof.
function entry(item: PackagePreview): CatalogFileEntry {
  if (!exact(item, "manifest", "digest")) invalid();
  const { manifest } = checkPreview(item);
  if (!exact(manifest, "schema", "id", "version", "requires", "contributes", "permissions")) invalid();
  for (const c of manifest.contributes) {
    const fields = c.query === "activity.groups/1" ? ["rules"] : c.query === "activity.counts/1" ? ["widget"] : [];
    if (!exact(c, "id", "slot", "query", "scope", ...fields)) invalid();
  }
  return { text: JSON.stringify(manifest), item, reference: packageReference(item) };
}

function project(raw: Preview, proof?: CatalogProof): CatalogFile {
  const numbered = !!proof && !!raw && Object.hasOwn(raw, "edition");
  const unavailable = raw && Object.hasOwn(raw, "unavailable");
  if (!exact(raw, "schema", "kind", "namespace", "packages", "withdrawn",
        ...(numbered ? ["edition"] : []), ...(unavailable ? ["unavailable"] : [])) ||
      raw.schema !== 1 || raw.kind !== "zerus-extension-catalog") invalid();
  const edition = numbered ? checkedEdition(raw.edition, proof.publicKey) : undefined;
  const { namespace, packages, withdrawn } = raw;
  const skipped = unavailable ? raw.unavailable : [];
  if (!validPackageLabel(namespace) || namespace === "studio" || namespace === "zerus" ||
      !Array.isArray(packages) || !Array.isArray(skipped) || (unavailable && !skipped.length) ||
      packages.length + skipped.length > 16 || !Array.isArray(withdrawn) || withdrawn.length > 32 ||
      !(packages.length || skipped.length || withdrawn.length)) invalid();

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
  // Unsupported listings occupy normal catalog capacity but have no
  // manifest, install proof or action. Withdrawals keep their own rules.
  for (const ref of skipped) {
    if (!exact(ref, "id", "version", "digest", "slot", "required", "supported")) invalid();
    const { id, version, digest, ...reason } = ref;
    if (!isSlotMismatch(reason) || active.has(id)) invalid();
    active.add(id);
    register({ id, version, digest });
  }
  for (const ref of withdrawn) {
    if (!exact(ref, "id", "version", "digest")) invalid();
    register(ref);
  }
  const result = { namespace, packages: listings, ...(skipped.length && { unavailable: skipped }), withdrawn };
  if (!proof) return result;
  const binding = { publisherKey: proof.publicKey, ...(edition && { edition }) };
  return { ...result, ...binding, withdrawn: withdrawn.map(ref => ({ ...ref, ...binding })),
    ...(edition && !edition.nextKey && withdrawn.length && { withdrawalProof: proof }) };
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

const validDigest = (v: unknown): v is string => typeof v === "string" && /^[0-9a-f]{64}$/.test(v);

// The native command owns the build's fixed GitHub request and byte pin.
// The resulting entries have the same authority as an unsigned local file.
export async function readReleaseCatalog(): Promise<CatalogFile> {
  try {
    const raw = await invoke<{ commit: string; digest: string; catalog: Preview }>("extension_release_catalog_preview");
    if (!exact(raw, "commit", "digest", "catalog") || typeof raw.commit !== "string" ||
        !/^[0-9a-f]{40}$/.test(raw.commit) || !validDigest(raw.digest)) invalid();
    return { ...project(raw.catalog), release: Object.freeze({ commit: raw.commit, digest: raw.digest }) };
  } catch { return invalid(); }
}

export type SavedRepository = { source: string; lastAccepted: number; revision: string };
export type RepositoryDetails = Readonly<{
  saved: Readonly<SavedRepository> | null;
  port: number | null;
  matches: boolean | null;
  publisherKey: string | null;
  checked: Readonly<{ verifiedAt: number; issuedAt: number; expiresAt: number; digest: string }> | null;
}>;
export type RepositoryRecovery = Readonly<{ source: string; lastAccepted: number; digest: string; publicKey: string }>;
export const validReplacement = (saved: SavedRepository, replacement: string) =>
  validDigest(replacement) && replacement !== saved.source;

async function repositoryCommand<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  // Reading local details or forgetting a binding is not a network check.
  const attempt = command === "extension_source_open" || command === "extension_repository_preview" ||
    command === "extension_repository_recovery_preview" || command === "extension_repository_recover" ||
    command === "extension_repository_remember" ? sourceAttempt.begin() : undefined;
  try {
    const result = await (args ? invoke<T>(command, args) : invoke<T>(command));
    attempt?.succeeded();
    return result;
  } catch (reason) {
    attempt?.failed(reason);
    if (typeof reason === "string" &&
        ["metadata", "publisher", "limits", "delegation", "download", "storage", "busy", "expired", "changed", "clock", "configuration"]
          .includes(reason)) throw reason;
    throw "unavailable";
  }
}

export function savedRepository(raw: SavedRepository): SavedRepository {
  if (!exact(raw, "source", "lastAccepted", "revision") || !validDigest(raw.source) ||
      !validPublisherSequence(raw.lastAccepted) || !validDigest(raw.revision))
    throw "storage";
  return Object.freeze({ source: raw.source, lastAccepted: raw.lastAccepted, revision: raw.revision });
}

export async function repositoryStatus(): Promise<SavedRepository | null> {
  const raw = await repositoryCommand<SavedRepository | null>("extension_repository_status");
  return raw === null ? null : savedRepository(raw);
}

// Local diagnostics only. A past check remains useful after expiry and
// while the descriptor is missing. It cannot authorize a package change.
export async function repositoryDetails(): Promise<RepositoryDetails> {
  const raw = await repositoryCommand<RepositoryDetails>("extension_repository_details");
  if (!exact(raw, "saved", "port", "matches", "publisherKey", "checked")) throw "storage";
  const saved = raw.saved === null ? null : savedRepository(raw.saved);
  const { port, matches, publisherKey, checked } = raw;
  if (port !== null && (!Number.isInteger(port) || port < 1024 || port > 65535)) throw "storage";
  if (saved && port !== null ? typeof matches !== "boolean" : matches !== null) throw "storage";
  if (matches ? !validPublisherKey(publisherKey) : publisherKey !== null) throw "storage";
  if (checked !== null) {
    if (!saved || !exact(checked, "verifiedAt", "issuedAt", "expiresAt", "digest")) throw "storage";
    const { verifiedAt, issuedAt, expiresAt, digest } = checked;
    if (!validDigest(digest) || !validEditionWindow(issuedAt, expiresAt) ||
        !Number.isSafeInteger(verifiedAt) || verifiedAt < issuedAt || verifiedAt >= expiresAt) throw "storage";
  }
  return Object.freeze({ saved, port, matches, publisherKey, checked: checked && Object.freeze({ ...checked }) });
}

export async function rememberRepository(file: CatalogFile): Promise<SavedRepository> {
  if (!file.repository || file.repositoryProof.repositorySaved || !file.edition) throw "changed";
  const { repositorySource: source, text } = file.repositoryProof;
  const result = savedRepository(await repositoryCommand("extension_repository_remember", { source, text }));
  if (result.source !== source || result.lastAccepted !== file.edition.sequence) throw "changed";
  return result;
}

export async function forgetRepository(saved: SavedRepository): Promise<void> {
  const result = await repositoryCommand("extension_repository_forget", savedRepository(saved));
  if (result !== null && result !== undefined) throw "storage";
}

function checkedRecovery(saved: SavedRepository, replacement: string, raw: RepositoryRecovery): RepositoryRecovery {
  if (!exact(raw, "source", "lastAccepted", "digest", "publicKey") ||
      !validPublisherSequence(raw.lastAccepted) || !validDigest(raw.digest) || !validPublisherKey(raw.publicKey))
    throw "publisher";
  if (raw.source !== replacement || !validReplacement(saved, replacement) || raw.lastAccepted <= saved.lastAccepted)
    throw "changed";
  return Object.freeze({ source: raw.source, lastAccepted: raw.lastAccepted, digest: raw.digest, publicKey: raw.publicKey });
}

export async function previewRecovery(current: SavedRepository, replacement: string): Promise<RepositoryRecovery> {
  const saved = savedRepository(current);
  if (!validReplacement(saved, replacement)) throw "changed";
  const raw = await repositoryCommand<RepositoryRecovery>("extension_repository_recovery_preview", { ...saved, replacement });
  return checkedRecovery(saved, replacement, raw);
}

export async function recoverRepository(current: SavedRepository, review: RepositoryRecovery): Promise<SavedRepository> {
  const saved = savedRepository(current);
  const { source: replacement, lastAccepted: edition, digest } = checkedRecovery(saved, review.source, review);
  const result = savedRepository(await repositoryCommand("extension_repository_recover", {
    ...saved, replacement, edition, digest,
  }));
  if (result.source !== replacement || result.lastAccepted !== edition) throw "changed";
  return result;
}

// Only this native source can attach a repository check to a mutation.
// Pasted catalogs have no way to supply that marker or choose an endpoint.
export async function readRepositoryCatalog(current: () => boolean = () => true,
  managed?: { config: ManagedConfig; saved: SavedRepository }): Promise<CatalogFile> {
  const config = managed?.config;
  if (config && (!config.matches || !validDigest(config.mirrorId))) throw "changed";
  const raw = await repositoryCommand<{ text: string; publicKey: string; source: string; saved: boolean; revision: string }>(
    managed ? "extension_source_open" : "extension_repository_preview",
    managed && { current: savedRepository(managed.saved), mirrorId: managed.config.mirrorId },
  );
  if (!current()) throw "unavailable";
  if (!exact(raw, "text", "publicKey", "source", "saved", "revision") || !validPublisherKey(raw.publicKey) ||
      typeof raw.text !== "string" || !validDigest(raw.source) || !validDigest(raw.revision) || typeof raw.saved !== "boolean")
    throw "publisher";
  const { text, publicKey, source, saved } = raw;
  if (managed && (!saved || source !== managed.saved.source || publicKey !== managed.config.publisherKey))
    throw "changed";
  const file = await readCatalogFile(text, publicKey).catch(reason => {
    throw reason === "expired" ? "expired" : "publisher";
  });
  if (!current()) throw "unavailable";
  if (file.namespace !== (config?.namespace ?? "orbit") || !file.edition || file.edition.nextKey) throw "publisher";
  if (managed && file.edition.sequence < managed.saved.lastAccepted) throw "changed";
  const now = Date.now() / 1000;
  if (now < file.edition.issuedAt || now >= file.edition.expiresAt) throw "expired";
  const verified = { text, publicKey, repository: true as const, repositorySource: source };
  const proof: RepositoryProof = config
    ? Object.freeze({ ...verified, repositorySaved: true, repositoryMirror: config.mirrorId, repositoryRevision: raw.revision })
    : Object.freeze({ ...verified, repositorySaved: saved });
  return {
    ...file, repository: true, repositoryProof: proof, repositoryRevision: raw.revision,
    ...(config && { managedAddress: config.address }),
    ...(file.withdrawalProof && { withdrawalProof: proof }),
    packages: file.packages.map(listing => ({ ...listing, proof })),
  };
}

export function catalogBlockReason(
  entry: CatalogFileEntry | CatalogPackage, installed?: InstalledPackage,
): "key" | "unsigned-local" | "unsigned-offer" | "sequence" | "handover" | undefined {
  const file = "kind" in entry ? undefined : entry;
  const edition = file?.edition;
  if (!installed?.publisherKey && edition?.nextKey) return "handover";
  if (!installed) return;
  const key = file?.proof?.publicKey;
  if (installed.publisherKey !== key) {
    if (!installed.publisherKey) return "unsigned-local";
    return key ? "key" : "unsigned-offer";
  }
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
