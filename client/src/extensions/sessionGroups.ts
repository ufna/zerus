import type { Session } from "../ui/sessions/types";
import { agentTeamMembership } from "./agentTeamAccess";
import { addProviderGroups } from "./providerSessionGroups";

// Keep native bindings authoritative. Neither source reads the fleet when empty.
export function sessionMembership(rows: () => readonly Session[], machineOf: (s: Session) => string | undefined) {
  return addProviderGroups(agentTeamMembership(rows, machineOf), rows, machineOf);
}
