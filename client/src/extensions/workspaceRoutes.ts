import { bundledWorkflows } from "./bundledWorkflows";

// These route policies are needed before the session frame is loaded.
// Keep them independent of screens, project stores and native IPC.
const routes = {
  taskview: { composer: "native", acceptFiles: false, closeOnSelection: true },
  team: { composer: "activity", acceptFiles: true, closeOnSelection: false },
  board: { composer: "native", acceptFiles: true, closeOnSelection: false },
  resident: { composer: "native", acceptFiles: false, closeOnSelection: true },
  providers: { composer: "native", acceptFiles: false, closeOnSelection: true },
  widgets: { composer: "native", acceptFiles: false, closeOnSelection: true },
} as const;

export type WorkspaceRoute = keyof typeof routes;
// Only route keys admitted here can be used to index the policy below.
const { taskview, team, ...independent } = routes;
export const workspaceRoutes = (bundledWorkflows ? routes : independent) as typeof routes;
export const isWorkspaceRoute = (tab: string): tab is WorkspaceRoute => typeof tab === "string" && Object.hasOwn(workspaceRoutes, tab);
