import { createComponent } from "solid-js";
import { tr } from "../i18n";
import type { TeamSummary, TeamView } from "../store/teams";
import type { Session } from "../ui/sessions/types";
import type { SessionGroupMember } from "../ui/sessions/session-groups";
import { TeamStrip } from "../ui/teams/TeamStrip";

export interface AgentTeamMember extends SessionGroupMember {
  member: string;
}

/** Only the followed roster's durable bindings establish membership. */
export function agentTeamIndex(available: boolean | undefined, summaries: readonly TeamSummary[], view: TeamView | undefined,
                              sessions: readonly Session[], machineOf: (s: Session) => string | undefined): Map<string, AgentTeamMember> {
  const result = new Map<string, AgentTeamMember>();
  if (available !== true) return result;
  const bindings = new Map<string, AgentTeamMember | null>();
  for (const team of summaries) {
    if (!["planning", "running", "paused"].includes(team.status)) continue;
    const members = [...(team.member_sessions ?? [])];
    if (team.lead_session && !members.some((m) => m.member === team.lead)) {
      members.push({ member: team.lead, role: "lead", ...team.lead_session });
    }
    const ordered: AgentTeamMember[] = [];
    for (const m of members) {
      if (!m.machine || !m.session_id) continue;
      const detail = view?.bar.id === team.id ? view.members.find((v) => v.id === m.member
        && v.state !== "removed" && v.session?.machine === m.machine && v.session.session_id === m.session_id) : undefined;
      const key = `${m.machine}\n${m.session_id}`;
      const primary = m.member === team.lead;
      const member: AgentTeamMember = {
        group: "team:" + team.id, placement: "collect", member: m.member, primary,
        label: detail?.role ?? m.role ?? "", order: 0,
        title: primary ? () => tr("Team: %1", team.name) : undefined,
        strip: primary && team.progress ? onOpen => createComponent(TeamStrip, { team, onOpen }) : undefined,
        destination: () => "team",
        present: (s, online) => agentTeamSession(s, member, online),
      };
      ordered.push(member);
      // A conflicting binding proves no membership, even across scanned pages.
      bindings.set(key, bindings.has(key) ? null : member);
    }
    ordered.sort((x, y) => x.label.localeCompare(y.label) || x.member.localeCompare(y.member))
      .forEach((m, i) => { m.order = i; });
  }
  for (const s of sessions) {
    const machine = machineOf(s);
    if (!machine) continue;
    const launch = `${machine}\nlaunch_id:${s.launchId}`;
    const member = s.launchId && bindings.has(launch) ? bindings.get(launch)
      : s.runId ? bindings.get(`${machine}\nrun_id:${s.runId}`) : undefined;
    if (member) result.set(s.key, member);
  }
  return result;
}

/** A live, quiet member without its first conversation is waiting for work. */
export function agentTeamSession(s: Session, member: AgentTeamMember | undefined, online: boolean): Session {
  if (!member || member.primary || !online || s.state !== "running" || s.processState !== "running" || s.conversationId
    || s.status !== "ready" || s.attention || (s.backgroundJobs ?? 0) > 0 || s.draft) return s;
  return { ...s, caption: "Waiting for a task" };
}
