import { validPackageId, type InstalledPackage, type PackagePreview, type PackageSnapshot } from "./packages";

export const MAX_PROFILE_PACKAGES = 16;
// Mirrors extension-contract::requirements. The order on each reference
// comes from its own manifest. A profile cannot request or grant permission.
export const PROFILE_PACKAGE_PERMISSIONS: readonly string[] = Object.freeze([
  "overview.attention.read/1", "overview.active.read/1", "overview.all.read/1", "overview.offline.read/1",
  "sessions.view.render/1", "session.progress.render/1", "session.subagents.render/1",
  "activity.breakdown.render/1", "activity.groups.render/1", "activity.counts.render/1", "teams.progress.render/1",
  "board.tasks.render/1", "board.assigned.render/1",
]);

export interface ProfilePackage {
  id: string;
  version: string;
  digest: string;
  permissions: readonly string[];
}

export interface PackageComparison {
  status: "incompatible" | "unavailable" | "missing" | "disabled" | "ready" | "older" | "newer" | "different" | "permissions";
  installed?: InstalledPackage;
  rollback: boolean;
}

export function packageReference({ manifest, digest }: PackagePreview): ProfilePackage {
  const { id, version, permissions } = manifest;
  return { id, version, digest, permissions: [...permissions] };
}

export function validVersion(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 32) return false;
  const parts = value.split(".");
  return parts.length === 3 && parts.every(n => /^(0|[1-9][0-9]{0,9})$/.test(n) && Number(n) <= 0xffffffff);
}

export function normalizePackages(input: unknown): ProfilePackage[] | undefined {
  if (!Array.isArray(input) || !input.length || input.length > MAX_PROFILE_PACKAGES) return;
  const references: ProfilePackage[] = [];
  const seen = new Set<string>();
  for (const item of input) {
    if (!item || typeof item !== "object" || Array.isArray(item) || Object.keys(item).length !== 4 ||
        !["id", "version", "digest", "permissions"].every(key => Object.hasOwn(item, key))) return;
    const { id, version, digest, permissions } = item;
    if (!validPackageId(id) || seen.has(id) || !validVersion(version) ||
        typeof digest !== "string" || !/^[a-f0-9]{64}$/.test(digest) ||
        !Array.isArray(permissions) || !permissions.length || permissions.length > 4 ||
        new Set(permissions).size !== permissions.length) return;
    for (const permission of permissions) if (!PROFILE_PACKAGE_PERMISSIONS.includes(permission)) return;
    seen.add(id);
    references.push({ id, version, digest, permissions: [...permissions] });
  }
  return references;
}

function samePermissions(want: ProfilePackage, item: PackagePreview) {
  const installed = item.manifest.permissions;
  return installed.length === want.permissions.length && want.permissions.every((p, i) => installed[i] === p);
}

export function matchesPackage(want: ProfilePackage, item: PackagePreview): boolean {
  return item.manifest.id === want.id && item.manifest.version === want.version &&
    item.digest === want.digest && samePermissions(want, item);
}

// Compare only against the snapshot already owned by the package viewer.
// "older" and "newer" describe the installed copy relative to the profile.
export function comparePackage(want: ProfilePackage, snapshot: PackageSnapshot | undefined): PackageComparison {
  if (!snapshot) return { status: "unavailable", rollback: false };
  const installed = snapshot.packages.find(item => item.manifest.id === want.id);
  if (!installed) return { status: "missing", rollback: false };
  const { manifest, previous } = installed;
  const rollback = !!previous && !installed.rollbackIncompatible && matchesPackage(want, previous);
  if (matchesPackage(want, installed)) {
    const status = installed.incompatible ? "incompatible" : installed.enabled ? "ready" : "disabled";
    return { status, installed, rollback };
  }
  const local = manifest.version.split(".").map(Number), target = want.version.split(".").map(Number);
  const diff = local[0] - target[0] || local[1] - target[1] || local[2] - target[2];
  const status = diff < 0 ? "older" : diff > 0 ? "newer" : samePermissions(want, installed) ? "different" : "permissions";
  return { status, installed, rollback };
}
