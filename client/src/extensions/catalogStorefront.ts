import { safetyBlock } from "./incidentDecisions";
import { tr, trNoop } from "../i18n";
import { catalogBlockReason, type CatalogFileEntry, type UnavailablePackage } from "./catalogFile";
import type { CatalogEntry } from "./extensionCatalog";
import { MAX_INSTALLED_PACKAGES, type PackageContribution, type PackageSnapshot } from "./packages";
import { permissionSource } from "./permissionLabels";
import { comparePackage } from "./profilePackages";

// These are the only three sources of cards: the shipped catalog, checked
// file listings and the native projections without an installable manifest.
export type Offer = CatalogEntry | CatalogFileEntry | UnavailablePackage;
export type Facets = { publisher: string; type: string; availability: string; compatibility: string };
export const allOffers: Facets = { publisher: "", type: "", availability: "", compatibility: "" };
export const offerId = (offer: Offer) => "id" in offer ? offer.id : offer.reference.id;
export const references = (offer: Offer) => "slot" in offer ? [] :
  "references" in offer ? offer.references : [offer.reference];

const slots = {
  "overview.metric/1": trNoop("Overview metrics"),
  "sessions.view/1": trNoop("Session views"),
  "session.inspector/1": trNoop("Session side panel"),
  "session.widget/1": trNoop("Session widgets"),
  "teams.phase/1": trNoop("Team phases"),
  "workspace.page/1": trNoop("Workspace pages"),
  "session.tab/1": trNoop("Session tabs"),
} satisfies Record<PackageContribution["slot"], string>;

export const typeLabels = {
  package: trNoop("Packages"),
  kit: trNoop("Extension kit"),
  ...slots,
};

function offerSlots(offer: Offer) {
  if ("slot" in offer) return [offer.slot];
  if ("references" in offer) return [];
  const manifest = "item" in offer ? offer.item.manifest : offer.manifest;
  return [...new Set(manifest.contributes.map(c => c.slot))];
}

// Match the task the user wants to do in the current UI language as well
// as the English labels. A namespace alone never supplies a publisher name.
export function storefrontFields(offer: Offer): string[] {
  const labels: string[] = [
    "kind" in offer ? trNoop("Included with Zerus") : trNoop("Open catalog"),
    "references" in offer ? typeLabels.kit : typeLabels.package,
    ...offerSlots(offer).map(slot => slots[slot as keyof typeof slots]),
  ];
  if ("slot" in offer) labels.push(trNoop("Newer API required"));
  for (const ref of references(offer)) labels.push(...ref.permissions.map(permissionSource));
  return labels.flatMap(label => [label, tr(label)]);
}

export type Availability = "install" | "update" | "installed" | "blocked" | "unknown";

export function offerState(offer: Offer, snapshot: PackageSnapshot | undefined):
    { availability: Availability; compatible: boolean; overLimitTotal?: number } {
  if ("slot" in offer) return { availability: "blocked", compatible: false };
  if (!snapshot) return { availability: "unknown", compatible: true };
  const states = references(offer).map(ref => comparePackage(ref, snapshot));
  const compatible = !states.some(s => s.status === "incompatible");
  // Only new IDs need space. A kit may be partly installed and an update
  // replaces one existing package, even at the installation limit.
  const missing = states.filter(s => s.status === "missing").length;
  const total = snapshot.packages.length + missing;
  if (total > MAX_INSTALLED_PACKAGES) return { availability: "blocked", compatible, overLimitTotal: total };
  const conflict = "references" in offer
    ? states.some(s => s.status === "older" && s.installed?.publisherKey)
    : catalogBlockReason(offer, states[0].installed);
  const blocked = !compatible || conflict || references(offer).some(ref => safetyBlock(snapshot.incidents, ref)) || states.some(s =>
    s.status === "different" || s.status === "permissions" || s.status === "newer");
  const availability = blocked ? "blocked" : missing ? "install"
    : states.some(s => s.status === "older") ? "update" : "installed";
  return { availability, compatible };
}

export function acceptsOffer(offer: Offer, filters: Facets, snapshot: PackageSnapshot | undefined) {
  const { publisher, type, availability, compatibility } = filters;
  if (publisher && publisher !== ("kind" in offer ? "bundled" : "file")) return false;
  if (type && type !== ("references" in offer ? "kit" : "package") && !offerSlots(offer).includes(type)) return false;
  if (!availability && !compatibility) return true;
  const state = offerState(offer, snapshot);
  return (!availability || state.availability === availability) &&
    (!compatibility || (compatibility === "supported") === state.compatible);
}
