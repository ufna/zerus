import { createHash } from "node:crypto";
import { expect, it } from "vitest";
import phase from "../../../crates/extension-contract/examples/phase-progress.json";
import board from "../../../crates/extension-contract/examples/board.json";
import activity from "./examples/activity.json";
import groups from "./examples/activity-groups.json";
import background from "./examples/background.json";
import fleet from "./examples/fleet-review.json";
import inspector from "./examples/inspector.json";
import messageMix from "./examples/message-mix-widget.json";
import type { InstalledPackage, PackageManifest, PackagePreview, PackageSnapshot } from "./packages";
import {
  comparePackage, matchesPackage, normalizePackages, packageReference, PROFILE_PACKAGE_PERMISSIONS,
} from "./profilePackages";

// Shared package fixtures and their canonical digests from extension-contract.
const previews: PackagePreview[] = [
  { manifest: background as PackageManifest, digest: "aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe" },
  { manifest: fleet as PackageManifest, digest: "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d" },
  { manifest: inspector as PackageManifest, digest: "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47" },
  { manifest: activity as PackageManifest, digest: "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c" },
  { manifest: groups as PackageManifest, digest: "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6" },
  { manifest: phase as PackageManifest, digest: "c97a16c9ae71dca2ce9388649d3999a076a36649061d89e96c4f6aa63bed5224" },
  { manifest: board as PackageManifest, digest: "2b3efeb3cb486b3da0cf8ea8dcfcdce630a6acac7ebc832ea3b762de7362dd9c" },
  { manifest: messageMix as PackageManifest, digest: "946638568efb016dcc8e61b1ce0265799399d12b1070b8146c46dca1d86573b3" },
];
const first = previews[0];
const ref = packageReference(first);
const local: InstalledPackage = { ...first, source: "local", enabled: true, previous: null };
const snapshot = (patch: Partial<InstalledPackage> = {}): PackageSnapshot =>
  ({ revision: 1, packages: [{ ...local, ...patch }] });

it("copies just the four ordered reference fields from each native preview", () => {
  const references = previews.map(packageReference);
  expect(normalizePackages(references)).toEqual(references);
  for (const [i, p] of previews.entries()) {
    const { id, version, permissions } = p.manifest;
    expect(createHash("sha256").update(JSON.stringify(p.manifest)).digest("hex")).toBe(p.digest);
    expect(references[i]).toEqual({ id, version, permissions, digest: p.digest });
    expect(references[i].permissions).not.toBe(permissions);
    expect(matchesPackage(references[i], p)).toBe(true);
  }
  expect(packageReference(local)).toEqual(ref);
  expect(new Set(PROFILE_PACKAGE_PERMISSIONS)).toEqual(new Set([
    ...references.flatMap(r => r.permissions), "overview.all.read/1", "overview.active.read/1",
  ]));
});

it("enforces native names, u32 triples, lowercase SHA-256 and one through four unique trusted permissions", () => {
  const invalid = (patch: object) => expect(normalizePackages([{ ...ref, ...patch }]), JSON.stringify(patch)).toBeUndefined();
  for (const id of ["name", ".name", "a..b", "0a.bar", "a.b-", "a.B", "a.b c", "a.b/../c", "a.b\n",
    "a.b:script", "a.è", "a." + "b".repeat(41), "a.".repeat(48) + "b", null]) invalid({ id });
  for (const version of ["1", "1.2", "1.2.3.4", "1.0.0-beta", "01.2.3", "0.01.0", "1.2.00", "+1.2.3",
    "1..3", "1.0.0 ", "4294967296.0.0", "1.2.4294967296", null]) invalid({ version });
  for (const digest of ["a".repeat(63), "b".repeat(65), ref.digest.toUpperCase(), "g".repeat(64), 1]) invalid({ digest });
  for (const permissions of [[], null, ref.permissions[0], [1], ["sessions.view.render/2"], ["raw.read/1"],
    [ref.permissions[0], ref.permissions[0]], PROFILE_PACKAGE_PERMISSIONS.slice(0, 5)]) invalid({ permissions });
  for (const extra of [{ source: "local" }, { enabled: true }, { manifest: background }, { path: "file" }]) invalid(extra);
  for (const key of Object.keys(ref)) invalid({ [key]: undefined });
});

it("distinguishes no snapshot, missing, disabled and enabled copies without mutating the installed state", () => {
  expect(comparePackage(ref, undefined)).toEqual({ status: "unavailable", rollback: false });
  expect(comparePackage(ref, snapshot(previews[1]))).toEqual({ status: "missing", rollback: false });
  const disabled = snapshot({ enabled: false });
  expect(comparePackage(ref, disabled)).toEqual({ status: "disabled", installed: disabled.packages[0], rollback: false });
  expect(disabled.packages[0].enabled).toBe(false);
  expect(comparePackage(ref, snapshot())).toEqual({ status: "ready", installed: local, rollback: false });
});

it("keeps an exact paused pin incompatible and withholds rollback hints for unsupported copies", () => {
  const reason = { slot: "session.inspector/1", required: 2, supported: 1 };
  const current = previews[4], pin = packageReference(current);
  for (const wasEnabled of [true, false]) {
    const paused = snapshot({ ...current, enabled: false, incompatible: { ...reason, wasEnabled } });
    const copy = paused.packages[0];
    expect(matchesPackage(pin, copy)).toBe(true);
    expect(packageReference(copy)).toStrictEqual(pin);
    expect(comparePackage(pin, paused)).toStrictEqual({ status: "incompatible", installed: copy, rollback: false });
  }
  const latest = { manifest: { ...current.manifest, version: "2.0.0" }, digest: "e".repeat(64), previous: current };
  expect(comparePackage(pin, snapshot(latest))).toMatchObject({ status: "newer", rollback: true });
  expect(comparePackage(pin, snapshot({ ...latest, rollbackIncompatible: reason })))
    .toMatchObject({ status: "newer", rollback: false });
});

it("compares installed versions numerically even if disabled or the digest changed", () => {
  for (const [version, status] of [
    ["1.4294967295.9", "older"], ["2.9.20", "older"], ["2.10.2", "older"],
    ["2.10.10", "newer"], ["2.11.0", "newer"], ["10.0.0", "newer"],
  ]) {
    const installed = snapshot({ manifest: { ...local.manifest, version }, enabled: false, digest: "b".repeat(64) });
    expect(comparePackage({ ...ref, version: "2.10.9" }, installed).status).toBe(status);
  }
});

it("reports ordered permission and digest drift separately and offers rollback only to an exact previous copy", () => {
  const other = { ...first, digest: "b".repeat(64) };
  const reordered = { ...first.manifest, permissions: [...ref.permissions].reverse() };
  expect(comparePackage(ref, snapshot(other)).status).toBe("different");
  expect(comparePackage(ref, snapshot({ ...other, manifest: reordered })).status).toBe("permissions");
  const latest = { ...other, manifest: { ...first.manifest, version: "1.0.0" } };
  expect(comparePackage(ref, snapshot({ ...latest, previous: first }))).toMatchObject({ status: "newer", rollback: true });
  for (const previous of [other, { ...first, manifest: reordered }, latest,
    { ...first, manifest: { ...first.manifest, id: "another.id" } },
    { ...first, manifest: { ...first.manifest, version: "0.2.0" } },
    { ...first, manifest: { ...first.manifest, permissions: ref.permissions.slice(1) } }]) {
    expect(matchesPackage(ref, previous)).toBe(false);
    expect(comparePackage(ref, snapshot({ ...latest, previous })).rollback).toBe(false);
  }
});
