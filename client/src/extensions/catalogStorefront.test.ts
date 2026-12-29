import { expect, it } from "vitest";
import { acceptsOffer, allOffers, offerState, storefrontFields } from "./catalogStorefront";
import board from "../../../crates/extension-contract/examples/board.json";
import messageMix from "./examples/message-mix-widget.json";
import { packageReference } from "./profilePackages";
import { extensionCatalog, type CatalogPackage } from "./extensionCatalog";
import { MAX_INSTALLED_PACKAGES, type InstalledPackage } from "./packages";

const kit = extensionCatalog[0];
const entry = extensionCatalog.find((item): item is CatalogPackage => item.id === "studio.groups" && item.kind === "package")!;
const installed: InstalledPackage = {
  source: "local", manifest: entry.manifest, digest: entry.reference.digest, enabled: true, previous: null,
};
const snapshot = (changes: Partial<InstalledPackage>) => ({ packages: [{ ...installed, ...changes }], revision: 1 });

it("finds a provider by either board surface and its render grants", () => {
  const item = { manifest: board as InstalledPackage["manifest"], digest: "b".repeat(64) };
  const offer = { text: JSON.stringify(board), reference: packageReference(item), item };
  expect(storefrontFields(offer)).toEqual(expect.arrayContaining(["Workspace pages", "Session tabs",
    "Show a local task board", "Show board tasks linked to this conversation"]));
  for (const type of ["workspace.page/1", "session.tab/1"])
    expect(acceptsOffer(offer, { ...allOffers, type }, undefined)).toBe(true);
  expect(acceptsOffer(offer, { ...allOffers, type: "teams.phase/1" }, undefined)).toBe(false);
});

it("filters widget listings by their own surface and describes the limited Activity grant", () => {
  const item = { manifest: messageMix as InstalledPackage["manifest"], digest: "a".repeat(64) };
  const offer = { text: JSON.stringify(messageMix), reference: packageReference(item), item };
  expect(storefrontFields(offer)).toEqual(expect.arrayContaining([
    "Session widgets", "Show counts and percentages from the selected session’s loaded Activity",
  ]));
  expect(acceptsOffer(offer, { ...allOffers, type: "session.widget/1" }, undefined)).toBe(true);
  expect(acceptsOffer(offer, { ...allOffers, type: "session.tab/1" }, undefined)).toBe(false);
});

it("distinguishes a missing inventory from a package available to install", () => {
  expect(offerState(entry, undefined).availability).toBe("unknown");
  expect(offerState(entry, { packages: [], revision: 1 }).availability).toBe("install");
  expect(offerState(entry, snapshot({})).availability).toBe("installed");
  expect(offerState(entry, snapshot({ enabled: false })).availability).toBe("installed");
  expect(offerState(kit, snapshot({})).availability).toBe("install");
});

it("respects the saved publisher and exact package fingerprint in update and kit filters", () => {
  const prior = { manifest: { ...installed.manifest, version: "0.0.1" }, digest: "ab".repeat(32) };
  const filter = { ...allOffers, availability: "update" };
  expect(acceptsOffer(entry, filter, snapshot(prior))).toBe(true);
  const signed = snapshot({ ...prior, publisherKey: "ab".repeat(32) });
  expect(acceptsOffer(entry, filter, signed)).toBe(false);
  expect(offerState(kit, signed)).toEqual({ availability: "blocked", compatible: true });
  expect(offerState(entry, snapshot({ digest: prior.digest }))).toEqual({ availability: "blocked", compatible: true });
});

it("distinguishes compatibility from update authority and carries paused requirements into kits", () => {
  const suspended = snapshot({ incompatible: { slot: "session.inspector/1", required: 2, supported: 1, wasEnabled: true } });
  for (const offer of [entry, kit]) {
    expect(acceptsOffer(offer, { ...allOffers, compatibility: "supported" }, suspended)).toBe(false);
    expect(acceptsOffer(offer, { ...allOffers, compatibility: "unsupported", availability: "blocked" }, suspended)).toBe(true);
  }
});

it("counts only missing kit members and allows upgrades and enables at the package limit", () => {
  const unrelated = Array.from({ length: MAX_INSTALLED_PACKAGES }, (_, index) => ({
    ...installed, manifest: { ...installed.manifest, id: "local.other" + index },
  }));
  const full = { revision: 1, packages: unrelated };
  const oneFree = { revision: 1, packages: unrelated.slice(1) };
  expect(offerState(kit, oneFree)).toEqual({ availability: "blocked", compatible: true, overLimitTotal: 17 });
  expect(offerState(entry, oneFree).availability).toBe("install");
  expect(offerState(entry, full).availability).toBe("blocked");
  expect(offerState(kit, { ...oneFree, packages: [installed, ...unrelated.slice(2)] }).availability).toBe("install");
  const prior = { ...installed, manifest: { ...installed.manifest, version: "0.0.1" } };
  expect(offerState(entry, { ...full, packages: [prior, ...oneFree.packages] }).availability).toBe("update");
  const disabled = { ...installed, enabled: false };
  expect(offerState(entry, { ...full, packages: [disabled, ...oneFree.packages] }).availability).toBe("installed");
});
