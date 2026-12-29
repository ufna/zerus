import { catalogPackageFor } from "./extensionCatalog";
import { matchesPackage, packageReference, type ProfilePackage } from "./profilePackages";
import type { ExtensionProfile } from "./profiles";
import type { CatalogFile, CatalogFileEntry } from "./catalogFile";
import { isBoardSlot, type InstalledPackage, type PackageChange, type PackagePreview, type PackageSnapshot } from "./packages";
import example from "./examples/catalogs/kiln.json";

export type PackageOrigin = "bundled" | "kit" | "example" | "release" | "catalog" | "signed" | "https" | "test"
  | "import" | "installed" | "rollback";

export function offerOrigin(entry: CatalogFileEntry, catalog?: CatalogFile): PackageOrigin {
  if (entry.proof?.repository) return entry.proof.repositoryMirror ? "https" : "test";
  if (entry.proof) return "signed";
  // Only the explicit example actions attach these flags. Never infer how a
  // file arrived from the package or namespace, even for an identical copy.
  if (catalog?.packages.includes(entry)) {
    if (catalog.example) return "example";
    if (catalog.release) return "release";
  }
  return "catalog";
}

const examplePin = packageReference(example.packages[0] as PackagePreview);

// An exact installed match describes the package contents, not how it
// arrived. Rollback keeps the current publisher key, even though the
// previous manifest itself carries no key.
export function reviewListing(item: PackagePreview, origin: PackageOrigin, publisherKey?: string) {
  const entry = catalogPackageFor(item);
  if (!entry?.official) return entry;
  if (publisherKey || ("publisherKey" in item && item.publisherKey)) return;
  if (origin === "bundled" || origin === "installed" || origin === "rollback") return entry;
}

// Credit the example shipped in this build. The submitting party and the
// key that can update a package are separate from these credits.
export function matchesExample(item: PackagePreview, origin: PackageOrigin) {
  if (origin === "bundled") {
    const entry = catalogPackageFor(item);
    return !!entry && !entry.official;
  }
  return (origin === "example" || origin === "release") && matchesPackage(examplePin, item);
}

export type PackageStep = Exclude<PackageChange["action"], "remember"> | "installed";
type Match = "enabled" | "disabled" | "paused" | "backup" | "missing" | "different";
type Library = { entries: readonly ExtensionProfile[]; damaged: boolean };

function state(ref: ProfilePackage, current?: PackagePreview, enabled?: boolean,
  backup?: PackagePreview | null, paused?: boolean): Match {
  if (!current) return "missing";
  if (matchesPackage(ref, current)) return paused ? "paused" : enabled ? "enabled" : "disabled";
  return backup && matchesPackage(ref, backup) ? "backup" : "different";
}

function dependency(ref: ProfilePackage, current: InstalledPackage | undefined, target: PackagePreview, step: PackageStep) {
  const before = state(ref, current, current?.enabled, current?.previous, !!current?.incompatible);
  const after = step === "installed" ? before : step === "remove" ? "missing" :
    step === "enable" || step === "disable" ? state(ref, current, step === "enable", current?.previous, !!current?.incompatible)
    : state(ref, target, false, step === "update" ? current : null);
  return { before, after };
}

export function packageImpact(item: PackagePreview, step: PackageStep, snapshot: PackageSnapshot | undefined, library?: Library) {
  const { id, contributes } = item.manifest;
  const current = snapshot?.packages.find(p => p.manifest.id === id);
  const profiles = (library?.entries ?? []).flatMap(profile => {
    const ref = profile.schema === 2 && profile.packages.find(p => p.id === id);
    return ref ? [{ name: profile.name, version: ref.version, ...dependency(ref, current, item, step) }] : [];
  });
  // The host merges by slot and query. Group reports share a card but may
  // apply different rules, so never call their results identical.
  const others = snapshot?.packages.filter(p => p.enabled && !p.incompatible && p.manifest.id !== id) ?? [];
  const shared = contributes.flatMap(part => {
    // Board and widget providers each own distinct views, even in a shared tab.
    if (isBoardSlot(part.slot) || part.slot === "session.widget/1") return [];
    const ids = others.filter(p => p.manifest.contributes.some(c =>
      c.slot === part.slot && c.query === part.query && c.scope === part.scope)).map(p => p.manifest.id);
    return ids.length ? [{ part, ids }] : [];
  });
  return { profiles, shared, incomplete: !library || library.damaged };
}
