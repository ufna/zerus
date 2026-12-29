import { lazy } from "solid-js";
import { tr, uiLanguage } from "../i18n";
import { subagentOpen } from "../store/ui";
import type { Session } from "../ui/sessions/types";
import { extensionsPaused } from "./diagnostics";
import { packages } from "./packages";
import type { ActivityHistogram } from "./activityBreakdown";
import type { WidgetRow } from "./widgetContract";

export function widgetSelection(row?: Session) {
  if (row && !row.archiveId && row.state !== "archived" && row.conversationId && row.runId && !subagentOpen())
    return JSON.stringify([row.computer, row.key, row.sessionId, row.conversationId, row.runId]);
}

// The package reader checks every descriptor before publishing a snapshot.
// A tab or a local command cannot activate a package or request other data.
export function widgetSources() {
  const snapshot = packages.snapshot();
  if (extensionsPaused() || !snapshot || packages.failed()) return [];
  return snapshot.packages.flatMap(({ enabled, incompatible, manifest, digest }) =>
    !enabled || incompatible || !manifest.permissions.includes("activity.counts.render/1") ? [] :
      manifest.contributes.flatMap(c => c.slot === "session.widget/1" && c.query === "activity.counts/1" &&
        c.scope === "selection" ? [{
          id: manifest.id, command: c.id, digest, widget: c.widget,
        }] : []));
}

export const widgetTab = {
  id: "widgets",
  entry: (row?: Session) => ({
    id: "widgets" as const, label: tr("Widgets"),
    show: !!widgetSelection(row) && widgetSources().some(item => item.widget.placements.includes("tab")),
  }),
  screen: lazy(() => import("../ui/sessions/SessionWidgets").then(m => ({ default: m.WidgetTab }))),
} as const;

const percents = {
  en: new Intl.NumberFormat("en", { style: "percent", maximumFractionDigits: 1 }),
  ru: new Intl.NumberFormat("ru", { style: "percent", maximumFractionDigits: 1 }),
};

export function widgetValue(row: WidgetRow, histogram: ActivityHistogram | undefined) {
  if (!histogram) return;
  const sum = (kinds: string[]) => kinds.reduce((value, kind) => value + (histogram.byKind.get(kind) ?? 0), 0);
  const count = sum(row.count);
  if (!row.of) return String(count);
  const total = sum(row.of);
  if (total) return percents[uiLanguage()].format(count / total);
}
