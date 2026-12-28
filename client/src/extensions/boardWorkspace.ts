import { createEffect, lazy } from "solid-js";
import { tr, trNoop } from "../i18n";
import { machineCards } from "../store/machines";
import { page, setPage, subagentOpen } from "../store/ui";
import type { Session } from "../ui/sessions/types";
import { boardProviders, type BoardBinding } from "./boards";
import { usePackages } from "./packages";

const uuid = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i;
const stableId = (id?: string) => id && uuid.test(id) && id !== "00000000-0000-0000-0000-000000000000"
  ? id.toLowerCase() : undefined;

// A child activity view is not the selected row's conversation. Never bind a
// card by name, machine alias, launch, run or a projected terminal target.
export function boardBinding(row: Session | undefined): BoardBinding | undefined {
  if (!row || subagentOpen()) return;
  const machine = stableId(machineCards[row.computer]?.machine_id);
  const conversation = stableId(row.conversationId);
  if (machine && conversation) return { machine, conversation };
}

const visible = () => boardProviders("page").length > 0;
const route = "boards";

// One trusted renderer per surface, regardless of how many packages offer
// the slot. Only the package list is followed while the board is closed.
export const boardWorkspace = {
  id: "board.tasks/1",
  pages: [{
    id: route, visible,
    screen: lazy(() => import("../ui/screens/ExtensionBoard").then(m => ({ default: m.BoardScreen }))),
  }],
  rail: [{ id: route, icon: "layers", label: trNoop("Boards"), tip: trNoop("Task boards"), visible }],
  tabs: [{
    id: "board",
    entry: (row: Session | undefined) => ({
      id: "board" as const, label: tr("Board"),
      show: !!row && boardProviders("tab").length > 0 && !!boardBinding(row),
    }),
    screen: lazy(() => import("../ui/screens/ExtensionBoard").then(m => ({ default: m.BoardTab }))),
  }],
  mount() {
    usePackages();
    createEffect(() => {
      if (page() === route && !visible()) setPage("sessions");
    });
  },
} as const;
