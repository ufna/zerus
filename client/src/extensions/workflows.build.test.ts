import { relative } from "node:path";
import { build } from "vite";
import { expect, it, vi } from "vitest";

it.each(["normal", "qualification"])("checks workflow and provider boundaries in the %s desktop, including lazy screens", async variant => {
  const reduced = variant === "qualification";
  vi.stubEnv("ZERUS_BUNDLED_WORKFLOWS", reduced ? "0" : undefined);
  try {
    const result = await build({ logLevel: "error", build: { write: false, emptyOutDir: false } });
    const files = [result].flat().flatMap(output => {
      if (!("output" in output)) throw new Error("Unexpected watch build");
      return output.output;
    });
    expect(files.some(file => file.fileName === ".zerus-unbundled")).toBe(reduced);
    const chunks = files.filter(file => file.type === "chunk");
    const modules = chunks.flatMap(chunk => Object.keys(chunk.modules))
      .filter(id => !id.startsWith("\0"))
      .map(id => relative(process.cwd(), id).replaceAll("\\", "/"));
    expect(modules).toEqual(expect.arrayContaining([
      "src/store/sessionTargets.ts", "src/ui/sessions/SessionList.tsx",
      "src/extensions/providerSessionGroups.tsx", "src/ui/providers/ProviderScreen.tsx",
      "src/ui/screens/settings/Extensions.tsx", "src/extensions/packages.ts", "src/ui/screens/ExtensionBoard.tsx",
    ]));
    // Both desktops ship catalog data. Executable examples and the native
    // operator must stay outside the webview, including raw source imports.
    expect(modules.filter(id => id.startsWith("../examples/") || id.startsWith("../scripts/extensions/provider_lab/") ||
      id.startsWith("src/extensions/examples/") && !/\.json(?:\?raw)?$/.test(id))).toEqual([]);
    const code = chunks.map(chunk => chunk.code).join("\n");
    expect(code).toContain("provider_views");
    if (!reduced) {
      expect(modules).toEqual(expect.arrayContaining(["src/extensions/taskWorkspace.tsx", "src/extensions/agentTeams.tsx"]));
      return;
    }
    expect(modules).toContain("src/extensions/noWorkflows.ts");
    const excluded = [
      "workflowBridge", "extensions/agentTeam", "extensions/task", "extensions/teamHandoff",
      "extensions/workspaceStreams", "store/task", "store/teams", "store/teamPlan", "store/heldInputs",
      "ui/teams/", "ui/screens/Task", "ui/screens/task", "ui/screens/Team", "ui/screens/Waiting",
      "ui/screens/ExtensionBoardLink", "ui/screens/settings/Teams", "ui/components/TaskMessageInputsDialog",
      "ui/sessions/SessionTaskImpact", "ui/sessions/ActivityTasks", "ui/styles/tasks", "ui/styles/team",
    ];
    expect(modules.filter(id => excluded.some(prefix => id.startsWith("src/" + prefix)))).toEqual([]);
    for (const command of ["tasks_follow", "task_page", "task_executor_submit", "task_assign",
      "team_member_models", "teams_probe", "desktop_service_task_message_inputs", "team.new"])
      expect(code.includes(command), command).toBe(false);
  } finally { vi.unstubAllEnvs(); }
}, 120_000);
