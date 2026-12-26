// @vitest-environment happy-dom
import { createComponent, createMemo, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { activityHistogram, type ActivityHistogram } from "../../extensions/activityBreakdown";
import example from "../../extensions/examples/activity-groups.json";
import { inspectorSources } from "../../extensions/inspectorPackages";
import * as packages from "../../extensions/packages";
import { chooseDropdown, dropdownOptions } from "../../perf/dropdown";
import { settingsReady } from "../../store/settings";
import { PackageGroups } from "./PackageGroups";

const bars = example as packages.PackageManifest;
const counts: packages.PackageManifest = {
  ...bars, id: "studio.counts",
  contributes: [{
    id: "events", slot: "session.inspector/1", scope: "selection", query: "activity.groups/1",
    rules: { display: "counts", groups: [
      { id: "messages", kinds: ["AgentMessage"] },
      { id: "tools", kinds: ["PostToolUse"] },
      { id: "errors", kinds: ["StopFailure"] },
    ] },
  }],
};
const types = ["UserPromptSubmit", "AgentMessage", "AgentMessage", "PreToolUse",
  "PostToolUse", "PostToolUse", "PostToolUse", "PostToolUseFailure", "StopFailure",
  "PermissionRequest", "private-unknown"];
const windowCounts = activityHistogram(types.length, i => types[i]);
const host = document.createElement("div");
const picker = () => host.querySelector<HTMLButtonElement>('[role="combobox"]');
const source = () => host.querySelector<HTMLElement>(".ipkg-sources")?.title;
const values = () => [...host.querySelectorAll(".ipkg-group-value")].map(el => el.textContent);
const meters = () => [...host.querySelectorAll("progress")].map(el => [el.value, el.max]);
let dispose: (() => void) | undefined;

beforeEach(async () => { await settingsReady; document.body.append(host); });
afterEach(() => {
  dispose?.();
  dispose = undefined;
  host.remove();
  vi.restoreAllMocks();
});

function mount() {
  const [active, install] = createSignal<readonly packages.PackageManifest[]>([]);
  vi.spyOn(packages, "activePackages").mockImplementation(active);
  const [current, update] = createSignal<ActivityHistogram>();
  const read = vi.fn(current);
  dispose = render(() => {
    const sources = createMemo(() => inspectorSources(active())["package-groups"]);
    return createComponent(PackageGroups, { get sources() { return sources(); }, read });
  }, host);
  return { install, update, read };
}

it("switches between packages with overlapping group IDs without combining counts or rescanning", () => {
  const { install, update, read } = mount();
  update(windowCounts);
  expect(read).not.toHaveBeenCalled();
  install([bars, counts]);
  expect(host.querySelectorAll(".icard")).toHaveLength(1);
  expect(dropdownOptions(picker()!).map(option => option.value)).toEqual([bars.id, counts.id]);
  expect(source()).toBe(bars.id);
  expect(values()).toEqual(["3", "4", "2"]);
  // Two unmatched records, including an unknown kind, still set the scale.
  expect(host.textContent).toContain("Matched 9 of 11 events in this window");
  expect(meters()).toEqual([[3, 11], [4, 11], [2, 11]]);
  expect(host.textContent).not.toContain("private-unknown");
  chooseDropdown(picker()!, counts.id);
  expect(source()).toBe(counts.id);
  expect(values()).toEqual(["2", "3", "1"]);
  expect(meters()).toEqual([]);
  expect(host.querySelector(".ipkg-rules")?.textContent).not.toContain("PreToolUse");

  const changed = structuredClone(counts);
  const item = changed.contributes[0];
  if (item.query !== "activity.groups/1") throw Error("Expected grouping rules");
  item.rules.groups[0].kinds = ["PermissionRequest"];
  install([bars, changed]);
  expect(source()).toBe(counts.id);
  expect(values()).toEqual(["1", "3", "1"]);
  picker()!.click();
  install([bars]);
  expect(picker()).toBeNull();
  expect(host.querySelector('[role="listbox"]')).toBeNull();
  expect(source()).toBe(bars.id);
  expect(values()).toEqual(["3", "4", "2"]);
  expect(meters()).toEqual([[3, 11], [4, 11], [2, 11]]);
  expect(read).toHaveBeenCalledOnce();
  install([]);
  update(undefined);
  expect(host.querySelector(".icard")).toBeNull();
  expect(read).toHaveBeenCalledOnce();
});

it("distinguishes an empty projection from a truncated window or zero matching events", () => {
  const { install, update } = mount();
  install([bars]);
  expect(host.querySelector(".icard")).toBeNull();
  update(activityHistogram(257, i => i === 256 ? "AgentMessage" : undefined));
  expect(host.textContent).toContain("Last 256 entries only");
  expect(values()).toEqual(["1", "0", "0"]);
  expect(meters()).toEqual([[1, 1], [0, 1], [0, 1]]);
  update(activityHistogram(2, () => "TurnStarted"));
  expect(host.textContent).not.toContain("Last 256 entries only");
  expect(values()).toEqual(["0", "0", "0"]);
  expect(meters()).toEqual([[0, 2], [0, 2], [0, 2]]);
  update(undefined);
  expect(host.querySelector(".icard")).toBeNull();
});

it("computes a localized rate only from observed outcomes regardless of group names and order", () => {
  const { install, update, read } = mount();
  const rate: packages.PackageManifest = {
    ...bars, id: "studio.rate",
    contributes: [{
      id: "events", slot: "session.inspector/1", scope: "selection", query: "activity.groups/1",
      rules: { display: "percentage", groups: [
        { id: "successes", kinds: ["PostToolUseFailure"] },
        { id: "failures", kinds: ["PostToolUse"] },
      ] },
    }],
  };
  const outcomes = () => [...host.querySelectorAll(".ipkg-outcomes dd")].map(el => el.textContent);
  update(windowCounts);
  expect(read).not.toHaveBeenCalled();
  install([rate, bars]);
  expect(outcomes()).toEqual(["25.0%", "3", "1"]);
  expect(host.textContent).toContain("Matched 4 of 11 events in this window");
  expect(meters()).toEqual([]);
  chooseDropdown(picker()!, bars.id);
  expect(outcomes()).toEqual([]);
  expect(values()).toEqual(["3", "4", "2"]);
  chooseDropdown(picker()!, rate.id);
  expect(read).toHaveBeenCalledOnce();
  for (const [successes, failures, expected] of [
    [2, 1, "33.3%"], [7, 2, "22.2%"], [3, 0, "0.0%"], [0, 2, "100.0%"], [15, 1, "6.3%"],
    [0, 0, "Unavailable"],
  ] as const) {
    update(activityHistogram(successes + failures + 7, i =>
      i < successes ? "PostToolUse" : i < successes + failures ? "PostToolUseFailure" : "PreToolUse"));
    expect(outcomes()).toEqual([expected, String(successes), String(failures)]);
  }
  update(activityHistogram(257, i => i === 0 ? "PostToolUseFailure" : "PostToolUse"));
  expect(outcomes()).toEqual(["0.0%", "256", "0"]);
  expect(host.textContent).toContain("Last 256 entries only");
  update({ byKind: new Map(), total: 0, truncated: false });
  expect(outcomes()).toEqual(["Unavailable", "0", "0"]);
  chooseDropdown(picker()!, bars.id);
  expect(values()).toEqual([]);
  chooseDropdown(picker()!, rate.id);
  expect(outcomes()).toEqual(["Unavailable", "0", "0"]);
  update(undefined);
  expect(host.querySelector(".icard")).toBeNull();
});
