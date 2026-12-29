import { expect, it } from "vitest";
import batch from "./examples/catalogs/kiln.json";
import board from "../../../crates/extension-contract/examples/board.json";
import studio from "./examples/profiles/studio.json";
import messageMix from "./examples/message-mix-widget.json";
import outcomes from "./examples/tool-outcomes-widget.json";
import { extensionCatalog, type CatalogPackage } from "./extensionCatalog";
import { matchesExample, offerOrigin, packageImpact, reviewListing } from "./packageImpact";
import type { InstalledPackage, PackagePreview } from "./packages";
import { packageReference } from "./profilePackages";
import type { ExtensionProfile } from "./profiles";

function installed(id: string): InstalledPackage {
  const entry = extensionCatalog.find((p): p is CatalogPackage => p.id === id && p.kind === "package")!;
  return { manifest: entry.manifest, digest: entry.reference.digest, source: "local", enabled: true, previous: null };
}

it("keeps boards separate when two packages contribute the same page and tab", () => {
  const item = { manifest: board as PackagePreview["manifest"], digest: "a".repeat(64) };
  const other: InstalledPackage = { manifest: { ...item.manifest, id: "another.board" },
    digest: "b".repeat(64), source: "local", enabled: true, previous: null };
  expect(packageImpact(item, "install", { revision: 1, packages: [other] }).shared).toEqual([]);
});

it("keeps widgets using the same query and local command independent", () => {
  const item = { manifest: outcomes as PackagePreview["manifest"], digest: "a".repeat(64) };
  const other: InstalledPackage = { manifest: messageMix as PackagePreview["manifest"],
    digest: "b".repeat(64), source: "local", enabled: true, previous: null };
  expect(packageImpact(item, "enable", { revision: 1, packages: [other] }).shared).toEqual([]);
});

it("keeps example credits separate from a file, an unsigned listing and the signing key", () => {
  const item = batch.packages[0] as PackagePreview;
  const entry = { text: JSON.stringify(item.manifest), reference: packageReference(item), item };
  const file = { namespace: "kiln", packages: [entry], withdrawn: [] };
  expect(offerOrigin(entry, file)).toBe("catalog");
  expect(offerOrigin(entry, { ...file, example: true })).toBe("example");
  expect(offerOrigin({ ...entry }, { ...file, example: true })).toBe("catalog");
  expect(offerOrigin(entry, { ...file, release: { commit: "a".repeat(40), digest: "b".repeat(64) } })).toBe("release");
  expect(offerOrigin({ ...entry, proof: { text: "catalog", publicKey: "a".repeat(64) } })).toBe("signed");
  expect(matchesExample(item, "catalog")).toBe(false);
  expect(matchesExample(item, "signed")).toBe(false);
  expect(matchesExample(item, "example")).toBe(true);
  expect(matchesExample({ ...item, digest: "e".repeat(64) }, "release")).toBe(false);
  expect(matchesExample({ ...item, manifest: { ...item.manifest, permissions: [] } }, "example")).toBe(false);
  const shipped = installed("studio.groups");
  expect(matchesExample(shipped, "bundled")).toBe(true);
  expect(matchesExample({ ...shipped, digest: item.digest }, "bundled")).toBe(false);
  for (const origin of ["installed", "kit", "import", "catalog", "signed", "rollback"] as const) {
    expect(matchesExample(shipped, origin)).toBe(false);
  }
});

it("keeps reviewed listing metadata tied to both exact contents and the review channel", () => {
  const item = batch.packages[0] as PackagePreview;
  expect(matchesExample(item, "bundled")).toBe(false);
  for (const origin of ["installed", "rollback", "bundled"] as const) {
    expect(reviewListing(item, origin)?.official?.namespace).toBe("kiln");
    expect(reviewListing(item, origin, "a".repeat(64))).toBeUndefined();
    expect(reviewListing({ ...item, digest: "e".repeat(64) }, origin)).toBeUndefined();
    expect(reviewListing({ ...item, manifest: { ...item.manifest, permissions: [] } }, origin)).toBeUndefined();
  }
  for (const origin of ["catalog", "signed", "https", "test", "example", "release", "import", "kit"] as const) {
    expect(reviewListing(item, origin)).toBeUndefined();
  }
});

it("identifies which pinned profile becomes disabled, missing or rollback-only after each change", () => {
  const active = installed("studio.inspector");
  const old = { digest: "e".repeat(64), manifest: { ...active.manifest, version: "0.0.1" } };
  const next = { digest: "f".repeat(64), manifest: { ...active.manifest, version: "0.2.0" } };
  const snapshot = { revision: 1, packages: [{ ...active, previous: old }] };
  const entries = [active, old, next, { ...active, digest: "b".repeat(64) }].map((item, index) =>
    ({ ...studio, name: "Profile " + index, packages: [packageReference(item)] }) as ExtensionProfile);
  const library = { entries, damaged: false };
  const states = (step: "disable" | "remove" | "update" | "rollback", item: PackagePreview) =>
    packageImpact(item, step, snapshot, library).profiles.map(p => [p.before, p.after]);
  expect(states("update", next)).toEqual([
    ["enabled", "backup"], ["backup", "different"], ["different", "disabled"], ["different", "different"],
  ]);
  expect(states("rollback", old)).toEqual([
    ["enabled", "different"], ["backup", "disabled"], ["different", "different"], ["different", "different"],
  ]);
  expect(states("disable", active).map(([, after]) => after)).toEqual(["disabled", "backup", "different", "different"]);
  expect(states("remove", active).every(([, after]) => after === "missing")).toBe(true);
  expect(packageImpact(active, "installed", snapshot).incomplete).toBe(true);
  expect(packageImpact(active, "installed", snapshot, { ...library, damaged: true }).incomplete).toBe(true);
});

it("finds shared cards and counters by query, ignoring the replaced version and inactive sources", () => {
  const fleet = installed("studio.fleet-review");
  const background = installed("studio.background");
  const snapshot = { revision: 1, packages: [fleet, background, installed("studio.inspector")] };
  expect(packageImpact(fleet, "update", snapshot).shared).toEqual([
    { part: fleet.manifest.contributes[0], ids: [background.manifest.id] },
  ]);
  const batchWatch = batch.packages[0] as PackagePreview;
  expect(packageImpact(batchWatch, "install", snapshot).shared).toEqual([
    { part: batchWatch.manifest.contributes[1], ids: ["studio.inspector"] },
  ]);
  background.enabled = false;
  expect(packageImpact(fleet, "installed", snapshot).shared).toEqual([]);
});
