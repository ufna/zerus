import { tr, trNoop } from "../i18n";
import activity from "./examples/activity.json";
import groups from "./examples/activity-groups.json";
import background from "./examples/background.json";
import fleet from "./examples/fleet-review.json";
import inspector from "./examples/inspector.json";
import studio from "./examples/profiles/studio.json";
import kitText from "./examples/profiles/studio-kit.json?raw";
import { packages, type PackageManifest, type PackagePreview } from "./packages";
import { matchesPackage, packageReference, type ProfilePackage } from "./profilePackages";

type Listing = { id: string; title: string; description: string };
export type CatalogPackage = Listing & { kind: "package"; reference: ProfilePackage; manifest: PackageManifest };
export type CatalogKit = Listing & { kind: "kit"; references: readonly ProfilePackage[]; text: string };
export type CatalogEntry = CatalogPackage | CatalogKit;

function bundled(manifest: PackageManifest, digest: string, title: string, description: string): CatalogPackage {
  const reference = packageReference({ manifest, digest });
  return { kind: "package", id: manifest.id, title, description, reference, manifest };
}

// These are the canonical digests published by the native contract tests.
// Listing and searching the shipped examples needs no package store access.
const examples = [
  bundled(fleet as PackageManifest, "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d",
    trNoop("Fleet review"), trNoop("Count sessions that need attention or lack current data in Overview.")),
  bundled(background as PackageManifest, "aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe",
    trNoop("Background sessions"), trNoop("Find sessions with background work and see the attention count in Overview.")),
  bundled(inspector as PackageManifest, "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47",
    trNoop("Plan and subagents"), trNoop("Track plan progress and see how many subagents are working.")),
  bundled(activity as PackageManifest, "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c",
    trNoop("Activity breakdown"), trNoop("Count prompts, replies, tool events and other events in loaded Activity.")),
  bundled(groups as PackageManifest, "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6",
    trNoop("Activity groups"), trNoop("Compare messages, tool events and errors in loaded Activity.")),
];

export const extensionCatalog: readonly CatalogEntry[] = Object.freeze([
  {
    kind: "kit", id: "studio-kit", references: studio.packages, text: kitText,
    title: trNoop("Studio kit"),
    description: trNoop("Combine the Studio profile with Activity groups, plan progress and subagent activity."),
  },
  ...examples,
]);

// A local edit can keep the shipped ID. Only an exact match may borrow
// the catalog title and description in installed cards and search results.
export function catalogPackageFor(item: PackagePreview): CatalogPackage | undefined {
  return examples.find(entry => matchesPackage(entry.reference, item));
}

// A profile can claim any ID and fingerprint. Only a native-verified kit
// or installed item matching the full claim can supply a bundled name.
export function catalogPackageTitle(item?: PackagePreview, claim?: ProfilePackage): string | undefined {
  if (!item || (claim && !matchesPackage(claim, item))) return;
  const entry = catalogPackageFor(item);
  return entry && tr(entry.title);
}

const labels = (entry: CatalogEntry) =>
  [entry.id, entry.title, tr(entry.title), entry.description, tr(entry.description)];

export function catalogFields(entry: CatalogEntry): string[] {
  const fields = labels(entry);
  const members = entry.kind === "package" ? [entry] : examples.filter(p => entry.references.some(ref => ref.id === p.id));
  for (const member of members) {
    if (member !== entry) fields.push(...labels(member));
    const { manifest } = member;
    fields.push(manifest.version, ...manifest.permissions, ...manifest.requires.features);
    for (const c of manifest.contributes) {
      fields.push(c.id, c.query);
      if (c.query === "activity.groups/1") {
        for (const group of c.rules.groups) fields.push(group.id, ...group.kinds);
      }
    }
  }
  return [...new Set(fields)];
}

export async function verifyCatalogPackage(entry: CatalogPackage): Promise<{ text: string; item: PackagePreview }> {
  if (!examples.includes(entry)) throw new Error("Unknown catalog package");
  const text = JSON.stringify(entry.manifest);
  const item = await packages.preview(text);
  if (!matchesPackage(entry.reference, item)) throw new Error("Catalog package mismatch");
  return { text, item };
}
