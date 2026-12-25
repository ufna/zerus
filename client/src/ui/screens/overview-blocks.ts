import { createMemo, untrack, type Accessor, type JSX } from "solid-js";
import { overviewBlocks } from "../../extensions/overview";
import { extensionEnabled, type ExtensionFor } from "../../extensions/registry";
import type { OverviewStats } from "../../store/overview";
import { overviewMachineCards } from "./OverviewMachines";
import { overviewAccountLimits } from "./OverviewLimits";

type BlockId = ExtensionFor<"overview.block">;
export interface OverviewContext {
  stats: Accessor<OverviewStats>;
  now: Accessor<number>;
  openMachineSessions(machine: string): void;
}
interface Block {
  toolbar: JSX.Element;
  body: JSX.Element;
}

const blocks: Record<BlockId, (context: OverviewContext) => Block> = {
  [overviewBlocks.machines]: overviewMachineCards,
  [overviewBlocks.limits]: overviewAccountLimits,
};

// Both placements share one Solid owner. Only a preference change remounts
// the block. The block's own computations follow the live catalog in place.
export function mountOverviewBlock(id: BlockId, context: OverviewContext) {
  return createMemo(() => extensionEnabled(id) ? untrack(() => blocks[id](context)) : undefined);
}
