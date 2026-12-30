import { createMemo } from "solid-js";
import type { SessionGroupMember } from "../ui/sessions/session-groups";
import type { Session } from "../ui/sessions/types";
import { agentTeamMembership } from "./agentTeamAccess";
import { addProviderGroups } from "./providerSessionGroups";

// Keep native bindings authoritative. Neither source reads the fleet when empty.
export function trackSessionMembership(rows: () => readonly Session[], machineOf: (s: Session) => string | undefined) {
  // The tab checks this same membership map at activation and before use.
  const lookup = (key: string): SessionGroupMember | undefined => index().get(key);
  const index = createMemo(() => addProviderGroups(agentTeamMembership(rows, machineOf), rows, machineOf, undefined, lookup));
  return index;
}
