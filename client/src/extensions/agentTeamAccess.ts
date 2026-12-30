import type { TeamTaskSource } from "../store/taskCreation";
import { agentTeamIndex, type AgentTeamMember } from "./agentTeamGroups";
import type { Session } from "../ui/sessions/types";
import { taskTeamChoices } from "../ui/teams/task-choices";
import { teams } from "../store/teams";
import { AGENT_TEAMS_ID, featureSupported } from "./registry";

// Shell and task contributions share the same local gate. Keep this small
// enough to use without importing a team screen or the task board.
export const agentTeamsAvailable = () => featureSupported(AGENT_TEAMS_ID) && teams.available() === true;

// Do not subscribe to the entire fleet when the local roster is empty.
export function agentTeamMembership(rows: () => readonly Session[], machineOf: (s: Session) => string | undefined) {
  const roster = agentTeamsAvailable() && teams.listed();
  if (!roster || !roster.length) return new Map<string, AgentTeamMember>();
  return agentTeamIndex(true, roster, teams.team(), rows(), machineOf);
}

export function taskDestinations(project: string | undefined, current?: TeamTaskSource["bar"]) {
  if (!agentTeamsAvailable() || !project) return [];
  const rows = teams.list()?.teams ?? [];
  // A task opened from a team may be beyond the list page or chooser limit.
  const listed = current && rows.find(row => row.id === current.id);
  const preferred = current?.project === project
    ? listed && listed.revision > current.revision ? listed : { ...current, home: listed?.home || current.home || "" }
    : undefined;
  return taskTeamChoices(true, preferred ? [preferred, ...rows.filter(row => row.id !== preferred.id)] : rows, project);
}

export const agentTeamForm = {
  available: agentTeamsAvailable,
  choices(project: string | undefined, source?: TeamTaskSource) {
    return taskDestinations(project, source?.bar ?? teams.team?.()?.bar);
  },
  routes(chosen: string, fromPage?: TeamTaskSource) {
    if (!chosen || !agentTeamsAvailable()) return;
    const open = teams.team?.();
    const source = open?.bar.id === chosen ? open : fromPage?.bar.id === chosen ? fromPage : undefined;
    return source?.routing_pipelines?.length ? source.routing_pipelines : undefined;
  },
};
