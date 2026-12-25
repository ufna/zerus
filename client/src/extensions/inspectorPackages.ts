import { createMemo } from "solid-js";
import { validActivityRules } from "./activityRules";
import { isPackagePart, planOrder, savePlanOrder, type PlanPart } from "./layouts";
import { packageCards, packageParts, type PackagePart } from "./inspectorSlots";
import { activePackages, usePackages, validPackageId, type PackageManifest } from "./packages";

type Sources = Readonly<Record<PackagePart, readonly string[]>>;

// Only the host's declared display slots cross into the inspector. Multiple
// enabled packages share a card, including its collapse state and position.
export function inspectorSources(manifests: readonly PackageManifest[]): Sources {
  const sources: Record<PackagePart, string[]> = {
    "package-progress": [], "package-subagents": [], "package-activity": [], "package-groups": [],
  };
  for (const manifest of manifests) {
    if (!validPackageId(manifest.id)) continue;
    for (const id of packageParts) {
      if (manifest.contributes.some(c => c.slot === "session.inspector/1" && c.scope === "selection" &&
          c.query === packageCards[id].query && (c.query !== "activity.groups/1" || validActivityRules(c.rules)))) {
        sources[id].push(manifest.id);
      }
    }
  }
  return sources;
}

export function useInspectorPackages() {
  usePackages();
  return createMemo(() => inspectorSources(activePackages()));
}

// Settings already owns a reader. Omit inactive package positions while
// editing, keeping their places when other rows move. Activation and the
// account or session identity are never part of a layout write.
export function inspectorEditor() {
  const sources = createMemo(() => inspectorSources(activePackages()));
  const available = (id: PlanPart) => !isPackagePart(id) || sources()[id].length > 0;
  const items = createMemo(() => planOrder().filter(available));
  function save(ids?: readonly PlanPart[]) {
    if (!ids) return savePlanOrder(undefined);
    if (ids.length !== items().length || !ids.every(available)) return Promise.resolve(false);
    let at = 0;
    return savePlanOrder(planOrder().map(id => available(id) ? ids[at++] : id));
  }
  return { items, save };
}
