import { tr } from "../i18n";
import { bus, type NoticeAction } from "../store/notices";
import { text } from "../store/settings";
import { openInspector } from "../store/inspector";
import { setDetailTab, setPage } from "../store/ui";
import { extensionOption } from "./options";
import { extensionsPaused } from "./diagnostics";
import { readLayout } from "./overviewLayout";
import { packages, type PackageChange } from "./packages";

const key = "extension-package-change";

function result(action: PackageChange["action"]) {
  switch (action) {
    case "install": return tr("Package installed. Enable it when you are ready.");
    case "update": return tr("Package updated. Review it before enabling it again.");
    case "rollback": return tr("Previous version restored and disabled.");
    case "enable": return tr("Package enabled.");
    case "disable": return tr("Package disabled.");
    case "remove": return tr("Package removed.");
    case "remember": return tr("Withdrawal warning saved on this device.");
  }
}

// Only a confirmed, current change can offer a link. The package supplies
// neither the destination nor the action. Never retain the import text.
export function packageNotice(action: PackageChange["action"], id: string, revision: number) {
  const snapshot = packages.snapshot();
  if (!extensionOption("packageNotices") || snapshot?.revision !== revision) return;
  const item = snapshot.packages.find(p => p.manifest.id === id);
  const links: NoticeAction[] = [];
  if (action === "enable" && item?.enabled) {
    const digest = item.digest;
    const link = (target: "dashboard" | "sessions" | "inspector" | "widgets", label: string) => {
      const allowed = () => {
        const active = packages.snapshot();
        return !extensionsPaused() && extensionOption("packageNotices") && !packages.saving() && active?.revision === revision &&
          active.packages.some(p => p.enabled && p.digest === digest && p.manifest.id === id) &&
          (target !== "dashboard" || !readLayout(text("client/overviewLayout")).hidden.metrics);
      };
      if (allowed()) links.push({ label, style: "ghost", disabled: () => !allowed(), run() {
        if (!allowed()) return;
        bus.clearNotice(key);
        if (target === "inspector") openInspector("plan");
        if (target === "widgets") setDetailTab("widgets");
        setPage(target === "dashboard" ? "dashboard" : "sessions");
      } });
    };
    if (item.manifest.contributes.some(c => c.slot === "sessions.view/1")) link("sessions", tr("Sessions"));
    const widget = item.manifest.contributes.find(c => c.slot === "session.widget/1")?.widget;
    if (widget?.placements.includes("tab")) link("widgets", tr("Widgets"));
    if (item.manifest.contributes.some(c => c.slot === "session.inspector/1") || widget?.placements.includes("inspector"))
      link("inspector", tr("Plan & agents"));
    if (item.manifest.contributes.some(c => c.slot === "overview.metric/1")) link("dashboard", tr("Overview"));
  }
  bus.notify("info", result(action), false, key, id, links.length ? { actions: links } : undefined);
}
