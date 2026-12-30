import { relative } from "node:path";
import { build } from "vite";
import { expect, it, vi } from "vitest";

it("builds the qualification desktop without linking either workflow, including lazy screens", async () => {
  vi.stubEnv("ZERUS_BUNDLED_WORKFLOWS", "0");
  try {
    const result = await build({ logLevel: "error", build: { write: false, emptyOutDir: false } });
    const files = [result].flat().flatMap(output => {
      if (!("output" in output)) throw new Error("Unexpected watch build");
      return output.output;
    });
    expect(files.some(file => file.fileName === ".zerus-unbundled")).toBe(true);
    const chunks = files.filter(file => file.type === "chunk");
    const modules = chunks.flatMap(chunk => Object.keys(chunk.modules))
      .filter(id => !id.startsWith("\0"))
      .map(id => relative(process.cwd(), id).replaceAll("\\", "/"));
    expect(modules).toEqual(expect.arrayContaining([
      "src/extensions/noWorkflows.ts", "src/store/sessionTargets.ts", "src/ui/sessions/SessionList.tsx",
      "src/extensions/providerSessionGroups.tsx", "src/ui/providers/ProviderScreen.tsx",
      "src/ui/screens/settings/Extensions.tsx", "src/extensions/packages.ts", "src/ui/screens/ExtensionBoard.tsx",
    ]));
    const excluded = [
      "workflowBridge", "extensions/agentTeam", "extensions/task", "extensions/teamHandoff",
      "extensions/workspaceStreams", "store/task", "store/teams", "store/teamPlan", "store/heldInputs",
      "ui/teams/", "ui/screens/Task", "ui/screens/task", "ui/screens/Team", "ui/screens/Waiting",
      "ui/screens/ExtensionBoardLink", "ui/screens/settings/Teams", "ui/components/TaskMessageInputsDialog",
      "ui/sessions/SessionTaskImpact", "ui/sessions/ActivityTasks", "ui/styles/tasks", "ui/styles/team",
    ];
    expect(modules.filter(id => excluded.some(prefix => id.startsWith("src/" + prefix)))).toEqual([]);
    const code = chunks.map(chunk => chunk.code).join("\n");
    expect(code).toContain("provider_views");
    for (const command of ["tasks_follow", "task_page", "task_executor_submit", "task_assign",
      "team_member_models", "teams_probe", "desktop_service_task_message_inputs", "team.new"])
      expect(code.includes(command), command).toBe(false);
  } finally { vi.unstubAllEnvs(); }
}, 120_000);
