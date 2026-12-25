import { afterEach, expect, it, vi } from "vitest";
import * as i18n from "../i18n";
import { featureDetails } from "./featureDetails";
import { extensionIds, extensions } from "./registry";

// The registry and translations may import preferences, but looking up
// feature descriptions must work before the store has loaded.
vi.mock("../store/settings", () => ({}));
afterEach(() => { vi.restoreAllMocks(); });

it("describes every registered feature without reading preferences or repeating its existing hint", () => {
  for (const id of extensionIds) {
    const { location, requirement } = featureDetails(id);
    expect(location.trim(), id).not.toBe("");
    expect(requirement.trim(), id).not.toBe("");
    expect(requirement, id).not.toBe(extensions[id].hint);
    if (extensions[id].slot === "analytics.tab") expect(location).toBe("Analytics");
    if (extensions[id].slot === "overview.block") expect(location).toBe("Overview");
    if (extensions[id].slot.startsWith("activity.")) expect(location).toBe("Activity");
  }
});

it("distinguishes session panels, host settings and independent data sources", () => {
  expect(featureDetails("session.goal").location).toBe("Plan & agents");
  expect(featureDetails("session.usage-breakdown").location).toBe("Details");
  expect(featureDetails("session.claude-loops").requirement).toContain("live Claude session");
  expect(featureDetails("session.processes").requirement).toContain("Settings");
  expect(featureDetails("teams.observed-timing").requirement).toContain("Agent Teams (preview)");
  expect(featureDetails("analytics.voice").requirement).toContain("separately");
  expect(featureDetails("analytics.tokens").requirement).not.toBe(featureDetails("analytics.activity").requirement);
});

it("translates both fields at lookup time for every feature", () => {
  const source = extensionIds.map(featureDetails);
  const localize = (value: string) => "Перевод " + value;
  vi.spyOn(i18n, "tr").mockImplementation(localize);
  for (const [i, id] of extensionIds.entries()) {
    expect(featureDetails(id)).toEqual({
      location: localize(source[i].location), requirement: localize(source[i].requirement),
    });
  }
});
