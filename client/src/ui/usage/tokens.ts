import { lazy } from "solid-js";
import { extensionOption } from "../../extensions/options";
import { extensionEnabled, type ExtensionFor } from "../../extensions/registry";
import { tr } from "../../i18n";
import { showProfileUsage, type UsageProfile } from "../../store/ui";

export interface TokenProps {
  profile?: UsageProfile;
  page: () => HTMLElement;
  hosts: string[];
  scope: string;
  profileVisit: boolean;
}

// Both entry points share one availability check. Opening Accounts or another
// Analytics tab must not load the token report, its forecasts or its worker.
const id = "analytics.tokens" satisfies ExtensionFor<"analytics.tab">;
const enabled = () => extensionEnabled(id);
const shortcut = () => enabled() && extensionOption("tokenShortcut");
export const tokenUsage = {
  enabled,
  tab: {
    id: "tokens",
    label: () => tr("Tokens"),
    component: lazy(() => import("./TokenUsage")),
  },
  accountAction: {
    icon: "analytics",
    label: () => tr("Token usage"),
    enabled: shortcut,
    open(profile: UsageProfile) {
      if (shortcut() && profile.id) showProfileUsage(profile);
    },
  },
} as const;
