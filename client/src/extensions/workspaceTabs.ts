import { widgetTab } from "./widgets";
import { sharedWorkspaces } from "./workspaceShared";
import { taskWorkspaces } from "./taskWorkspace";
import { featureSupported } from "./registry";

// Sessions can open independently of the shell. Load only workspaces that
// contribute session tabs, keeping unrelated discovery stores out of this path.
export const sessionOnlyWorkspaces = taskWorkspaces.filter(item => featureSupported(item.id));
const tabWorkspaces = [...sessionOnlyWorkspaces, ...sharedWorkspaces];
export const workspaceTabs = [...tabWorkspaces.flatMap(item => [...item.tabs]), widgetTab];
export const workspaceInspectorTabs = tabWorkspaces.flatMap(item => "inspector" in item ? [item.inspector] : []);

export function mountSessionWorkspaces() {
  for (const item of tabWorkspaces) if ("mountSession" in item) item.mountSession();
}
