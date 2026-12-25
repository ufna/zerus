import { lazy } from "solid-js";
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
export const tokenUsage = {
  enabled,
  tab: {
    id: "tokens",
    label: () => tr("Tokens"),
    component: lazy(() => import("./TokenUsage")),
  },
  accountAction: {
    label: () => tr("Token usage"),
    open(profile: UsageProfile) {
      if (enabled() && profile.id) showProfileUsage(profile);
    },
  },
} as const;
