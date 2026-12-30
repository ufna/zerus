import type { JSX } from "solid-js";
import type { WorkspaceRoute } from "../../extensions/workspaceRoutes";
import type { Session } from "./types";

/** Local presentation only. Only trusted workspace code supplies callbacks. */
export interface SessionGroupMember {
  group: string;
  placement: "local" | "collect";
  primary: boolean;
  order: number;
  label: string;
  title?: () => string;
  strip?: (open: () => void) => JSX.Element;
  destination?: () => WorkspaceRoute | undefined;
  present?: (session: Session, online: boolean) => Session;
}

/** Collect across projects only on request. Catalog assignments stay intact. */
export function groupProjects(groups: Map<string, Session[]>, index: ReadonlyMap<string, SessionGroupMember>,
                                  visible: (s: Session) => boolean = () => true, projects: readonly string[] = []): Map<string, Session[]> {
  if (!index.size || !Array.from(index.values()).some(m => m.placement === "collect")) return groups;
  const projectOf = new Map<string, string>();
  for (const [project, sessions] of groups) for (const s of sessions) {
    const member = index.get(s.key);
    if (member?.placement === "collect" && visible(s) && (!projects.length || projects.includes(project)) && (member.primary || !projectOf.has(member.group))) projectOf.set(member.group, project);
  }
  if (!projectOf.size) return groups;
  const result = new Map<string, Session[]>();
  for (const [project, sessions] of groups) for (const s of sessions) {
    const member = index.get(s.key);
    const destination = member ? projectOf.get(member.group) ?? project : project;
    const list = result.get(destination) ?? [];
    list.push(s);
    result.set(destination, list);
  }
  return result;
}

/** A primary member can collect its visible peers under a single card. */
export function groupParents(index: ReadonlyMap<string, SessionGroupMember>): Map<string, string> {
  const primaries = new Map<string, string>();
  for (const [key, member] of index) if (member.primary) primaries.set(member.group, key);
  const parents = new Map<string, string>();
  for (const [key, member] of index) {
    const primary = primaries.get(member.group);
    if (!member.primary && primary && primary !== key) parents.set(key, primary);
  }
  return parents;
}

/** Preserve ordinary order, placing each group at its first visible member. */
export function orderGroupedSessions(sessions: readonly Session[], index: ReadonlyMap<string, SessionGroupMember> | undefined): readonly Session[] {
  if (!index?.size) return sessions;
  const groups = new Map<string, Session[]>();
  for (const s of sessions) {
    const member = index.get(s.key);
    if (member) {
      const group = groups.get(member.group) ?? [];
      group.push(s); groups.set(member.group, group);
    }
  }
  if (!groups.size) return sessions;
  for (const group of groups.values()) group.sort((a, b) => {
    const x = index.get(a.key)!, y = index.get(b.key)!;
    return Number(y.primary) - Number(x.primary) || x.order - y.order;
  });
  const result: Session[] = [], seen = new Set<string>();
  for (const s of sessions) {
    const member = index.get(s.key);
    if (!member) result.push(s);
    else if (!seen.has(member.group)) { seen.add(member.group); result.push(...groups.get(member.group)!); }
  }
  return result;
}
