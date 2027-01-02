import { createContext } from "solid-js";
import type { createQueueIndex } from "./InspectorQueue";

// Outbox cards can read navigation and time without loading the inspector
// or subscribing to the live session store themselves.
export const QueueIndex = createContext<ReturnType<typeof createQueueIndex>>();

export const queuedDate = (at?: number) =>
  at !== undefined && at > 0 && at < 253_402_300_800 ? new Date(at * 1000) : undefined;
