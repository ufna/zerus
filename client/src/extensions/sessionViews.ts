import { createEffect, createMemo, onCleanup } from "solid-js";
import { setStateFilterRaw, stateFilter } from "../store/ui";
import { activePackages, usePackages, validPackageId } from "./packages";

// The host owns the predicate, counts, scopes and selection. A manifest can
// only request a known view. Multiple sources share one control.
export function useSessionViews() {
  usePackages();
  const background = createMemo(() => activePackages()
    .filter(p => validPackageId(p.id) && p.contributes.some(c => c.slot === "sessions.view/1" &&
      c.scope === "selection" && c.query === "sessions.background/1"))
    .map(p => p.id).join(", "));
  const clear = () => {
    // All chosen explicitly clears a folder. Losing a view must not do so.
    if (stateFilter() === "background") setStateFilterRaw("all");
  };
  createEffect(() => { if (!background()) clear(); });
  onCleanup(clear);
  return { background, clear };
}
