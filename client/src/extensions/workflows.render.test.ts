// @vitest-environment happy-dom
import { expect, it, vi } from "vitest";
import { INSPECTOR_TABS } from "../store/inspector";
import { command } from "../store/shortcuts";
import { page } from "../store/ui";
import { resolveSection, SECTIONS } from "../ui/screens/settings/sections";
import { extensionIds, featureSupported, profileExtensionIds } from "./registry";
import { workspaceDialogs, workspacePages, workspaceRail, workspaceSettings, workspaceTabs } from "./workspace";
import { isWorkspaceRoute, workspaceRoutes } from "./workspaceRoutes";

// Test admission independently of physical module exclusion in the build test.
vi.hoisted(() => history.replaceState(null, "", "/?page=teams&section=teams"));
vi.mock("./bundledWorkflows", () => ({ bundledWorkflows: false }));

it("omits unlinked workflows from navigation, saved preferences and settings", () => {
  expect(page()).toBe("sessions");
  expect(command("team.new")).toBeUndefined();
  expect(command("session.new")).toBeDefined();
  expect(INSPECTOR_TABS).toEqual(["plan", "details", "worktrees"]);
  expect(workspaceDialogs).toEqual([]);
  expect(workspaceTabs.map(item => item.id)).toEqual(["board", "resident", "providers", "widgets"]);
  expect(Object.keys(workspaceRoutes)).toEqual(workspaceTabs.map(item => item.id));
  expect(isWorkspaceRoute("taskview")).toBe(false);
  expect(isWorkspaceRoute("team")).toBe(false);
  for (const entries of [workspacePages, workspaceRail]) {
    const ids = entries.map(item => item.id);
    expect(ids).toEqual(expect.arrayContaining(["providers", "boards", "services"]));
    for (const id of ["team", "teams", "team-catalog", "waiting"]) expect(ids).not.toContain(id);
  }
  expect(workspaceSettings.some(item => item.id === "teams")).toBe(false);
  expect(resolveSection("teams")).not.toBe("teams");
  const manager = SECTIONS.find(item => item.id === "extensions")!;
  expect(manager.topics.some(topic => topic.anchor === "extension-handoffs" && topic.visible?.())).toBe(false);
  for (const id of ["workspace.tasks", "workspace.agent-teams", "tasks.image-previews",
    "activity.task-links", "teams.observed-timing"] as const) {
    expect(extensionIds).not.toContain(id);
    expect(profileExtensionIds).not.toContain(id);
    expect(featureSupported(id)).toBe(false);
  }
});
