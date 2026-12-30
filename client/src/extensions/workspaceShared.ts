import { teamWorkspaces } from "./agentTeams";
import { boardWorkspace } from "./boardWorkspace";
import { providerWorkspace } from "./providerWorkspace";
import { residentWorkspace } from "./residentWorkspace";
import { featureSupported } from "./registry";

// Only contributions with both shell pages and session tabs belong here.
// Each entry mounts once, even though its two surfaces load independently.
export const sharedWorkspaces = [...teamWorkspaces.filter(item => featureSupported(item.id)), boardWorkspace, residentWorkspace, providerWorkspace];
