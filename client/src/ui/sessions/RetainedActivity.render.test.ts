// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import groups from "../../extensions/examples/activity-groups.json";
import activity from "../../extensions/examples/activity.json";
import * as extensions from "../../extensions/packages";
import { settingsReady } from "../../store/settings";
import { PackageActivity } from "./PackageActivity";
import { PackageGroups } from "./PackageGroups";

const host = document.createElement("div");
const digest = "f".repeat(64);
const selection = { name: "codex/example", session_id: "s", run_id: "r", conversation_id: "c" };
const first = {
  schema: 2, scope: "retained_activity", package_digest: digest, checkpoint: "cursor",
  rows: 1024, excluded: 4, partial: true, malformed: 1, oversized: 2,
};
let dispose: (() => void) | undefined;

beforeEach(async () => { await settingsReady; document.body.append(host); });
afterEach(() => {
  dispose?.();
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function install(manifest: extensions.PackageManifest) {
  const invoke = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  vi.spyOn(extensions, "activePackages").mockReturnValue([manifest]);
  vi.spyOn(extensions.packages, "saving").mockReturnValue(false);
  vi.spyOn(extensions.packages, "snapshot").mockReturnValue({
    revision: 1, packages: [{ manifest, enabled: true, digest, source: "local", previous: null }],
  });
  return invoke;
}

const section = () => host.querySelector<HTMLDetailsElement>(".ipkg-retained")!;
const count = () => section().querySelector<HTMLButtonElement>(".btn")!;
const values = () => [...section().querySelectorAll("dd")].map(el => el.textContent);

it("reads groups only on demand and keeps a separate total across busy and retry", async () => {
  const invoke = install(groups as extensions.PackageManifest);
  const [selected, select] = createSignal<typeof selection | undefined>();
  dispose = render(() => createComponent(PackageGroups, {
    sources: [groups.id], get selection() { return selected(); },
    read: () => ({ byKind: new Map([["PreToolUse", 3]]), total: 3, truncated: true }),
  }), host);
  expect(section()).toBeNull();
  select(selection);
  section().open = true;
  expect(invoke).not.toHaveBeenCalled();
  expect(section().textContent).toContain(groups.id);
  invoke.mockResolvedValueOnce({ ...first, groups: { messages: 1, tools: 1014, errors: 0 }, ungrouped: 2 });
  count().click();
  await vi.waitFor(() => expect(count().textContent).toBe("Continue counting"));
  expect(values()).toEqual(["1", "1014", "0", "2"]);
  expect(section().textContent).toContain("Inherited entries excluded: 4");
  expect(section().textContent).toContain("Invalid entries: 1, too large: 2");
  invoke.mockRejectedValueOnce("busy");
  count().click();
  await vi.waitFor(() => expect(section().textContent).toContain("History is busy"));
  invoke.mockResolvedValueOnce({ ...first, checkpoint: null, groups: { messages: 1, tools: 1014, errors: 0 }, ungrouped: 2 });
  count().click();
  await vi.waitFor(() => expect(section().textContent).toContain("End of history. Entries read: 2048"));
  expect(invoke.mock.calls[1]).toEqual(invoke.mock.calls[2]);
  expect(values()).toEqual(["2", "2028", "0", "4"]);
  expect(host.querySelector(".ipkg-window")?.textContent).toContain("Matched 3 of 3");
  expect(count().textContent).toBe("Reset counts");
  count().click();
  expect(values()).toEqual([]);
  expect(invoke).toHaveBeenCalledTimes(3);
});

it("leaves the live breakdown alone and drops retained counts on a different run", async () => {
  const invoke = install(activity as extensions.PackageManifest);
  const [selected, select] = createSignal(selection);
  dispose = render(() => createComponent(PackageActivity, {
    sources: [activity.id], get selection() { return selected(); },
    read: () => ({ prompts: 1, replies: 1, tools: 1, other: 1, truncated: false }),
  }), host);
  section().open = true;
  invoke.mockResolvedValueOnce({ ...first, breakdown: { prompts: 5, replies: 7, tools: 1000, other: 5 } });
  count().click();
  await vi.waitFor(() => expect(values()).toEqual(["5", "7", "1000", "5"]));
  expect(host.querySelector(".ipkg-window")?.textContent).toContain("Events counted in this window 4");
  select({ ...selection, run_id: "new" });
  expect(values()).toEqual([]);
  expect(count().textContent).toBe("Count history");
  expect(invoke).toHaveBeenCalledTimes(1);
});
