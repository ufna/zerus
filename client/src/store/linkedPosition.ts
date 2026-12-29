import { createSignal } from "solid-js";

/** One pending visit, including when the Activity view has yet to mount. */
export const [linkedPosition, setLinkedPosition] = createSignal<{
  key: string; conversation: string; run: string; expires: number;
} & ({ seq: number; rowId?: never } | { rowId: string; seq?: never })>();
