// Qualification-only implementations of the shell integration points.
// Keep the Activity context boundary and the session dialogs' lifecycle.
// No native reads, writes, lazy dialogs or workspace registrations.
import { createContext } from "solid-js";
import type { SessionGroupMember } from "../ui/sessions/session-groups";

export const taskWorkspaces = [];
export const teamWorkspaces = [];
export const agentTeamMembership = () => new Map<string, SessionGroupMember>();
export const receiveWorkspaceStreams = () => {};
export const TaskSession: typeof import("../ui/sessions/ActivityTasks").TaskSession = createContext();
export const ActivityTasks = () => null;
export const ActivityTaskLink = () => null;
export const taskDragOver = () => {};
export const taskDrop = () => {};
export const impactProject = () => undefined;
export const createTaskImpact: typeof import("../ui/sessions/SessionTaskImpact").createTaskImpact = () => ({
  Panel: () => null, blocked: () => false, capture: () => async () => {},
});
export const BoardTaskLink = () => null;
export const localTaskTarget = () => undefined;
export const AgentTeamsCard = () => null;
export const teamsPreviewState = () => "off";
export const TeamHandoffs = () => null;
export const TaskMessageInputsDialog = () => null;
