import { extensionEnabled, type ExtensionFor } from "./registry";

// Native visibility and manual refresh use the same choices as the block
// host. This module has no imports from the Overview route.
export const overviewBlocks = {
  machines: "overview.machines",
  limits: "overview.account-limits",
} as const satisfies Record<string, ExtensionFor<"overview.block">>;

export const showOverviewMachines = () => extensionEnabled(overviewBlocks.machines);
export const showOverviewLimits = () => extensionEnabled(overviewBlocks.limits);
