// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import groups from "../../extensions/examples/activity-groups.json";
import activity from "../../extensions/examples/activity.json";
import * as extensions from "../../extensions/packages";
import { chooseDropdown, dropdownOptions } from "../../perf/dropdown";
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

it.each(["breakdown", "groups"] as const)("returns to the paused %s source after reordering and re-enabling", async kind => {
  const invoke = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const primary: extensions.InstalledPackage = {
    manifest: (kind === "breakdown" ? activity : groups) as extensions.PackageManifest,
    digest, enabled: true, source: "local", previous: null,
  };
  const secondary = {
    ...primary, manifest: { ...primary.manifest, id: "studio.other" }, digest: "a".repeat(64),
  };
  const [snapshot, update] = createSignal({ revision: 1, packages: [primary, secondary] });
  vi.spyOn(extensions.packages, "snapshot").mockImplementation(snapshot);
  const props = {
    get sources() { return extensions.activePackages().map(item => item.id); },
    selection,
    read: vi.fn(() => undefined),
  };
  dispose = render(() => kind === "breakdown"
    ? createComponent(PackageActivity, props) : createComponent(PackageGroups, props), host);
  const picker = () => host.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  const job = () => host.querySelector<HTMLDetailsElement>(".ipkg-job")!;
  const action = (label: string) => [...job().querySelectorAll("button")].find(b => b.textContent === label);
  const active = () => job().querySelector("bdi")?.textContent;
  const token = "b".repeat(64);
  const paused = {
    schema: 2, scope: "retained_activity", status: "paused", token, reason: "requested",
    package_digest: secondary.digest, rows: 2, pages: 1, malformed: 0, oversized: 0, excluded: 0, partial: false,
    ...(kind === "breakdown" ? { breakdown: { prompts: 1, replies: 1, tools: 0, other: 0 } }
      : { groups: { messages: 2, tools: 0, errors: 0 }, ungrouped: 0 }),
  };
  expect(dropdownOptions(picker()).map(option => option.value)).toEqual([primary.manifest.id, secondary.manifest.id]);
  expect(active()).toBe(primary.manifest.id);
  update({ revision: 2, packages: [secondary, primary] });
  expect(active()).toBe(primary.manifest.id);
  chooseDropdown(picker(), secondary.manifest.id);
  expect(active()).toBe(secondary.manifest.id);
  expect(section().textContent).toContain(secondary.manifest.id);
  expect(invoke).not.toHaveBeenCalled();

  const inspect = async () => {
    job().open = true;
    invoke.mockResolvedValueOnce(paused);
    action("Check saved report")!.click();
    await vi.waitFor(() => expect(action("Resume report")).toBeTruthy());
  };
  await inspect();
  const oldResume = action("Resume report")!;
  const oldCount = count();
  action("New report…")!.click();
  const oldReplace = action("Replace and start")!;
  update({ revision: 3, packages: [primary, { ...secondary, enabled: false }] });
  expect(active()).toBe(primary.manifest.id);
  expect(picker()).toBeNull();
  expect(action("Replace and start")).toBeUndefined();
  update({ revision: 4, packages: [primary, secondary] });
  expect(active()).toBe(secondary.manifest.id);
  expect(action("Resume report")).toBeUndefined();
  expect(invoke).toHaveBeenCalledTimes(1);

  await inspect();
  update({ revision: 5, packages: [primary, { ...secondary, digest: "c".repeat(64) }] });
  expect(action("Resume report")).toBeUndefined();
  expect(host.textContent).not.toContain("Paused at your request");
  expect(invoke).toHaveBeenCalledTimes(2);
  update({ revision: 6, packages: [secondary, primary] });
  await inspect();
  // Exercise old handlers even if a stale DOM node is reattached to the
  // document after the identical package and paused token return.
  for (const old of [oldCount, oldResume, oldReplace]) {
    expect(old.isConnected).toBe(false);
    host.append(old);
    old.click();
    old.remove();
  }
  expect(invoke).toHaveBeenCalledTimes(3);
  invoke.mockResolvedValueOnce({ ...paused, status: "complete", reason: null });
  action("Resume report")!.click();
  await vi.waitFor(() => expect(job().textContent).toContain("End of retained history"));
  expect(invoke.mock.calls.at(-1)?.slice(0, 2)).toEqual(["extension_activity_job", { request: {
    ...selection, revision: 6, id: secondary.manifest.id, digest: secondary.digest, action: "resume", token,
  } }]);
  expect(props.read).toHaveBeenCalledOnce();
  update({ revision: 7, packages: [] });
  expect(host.querySelector(".icard")).toBeNull();
});

it("limits remote sessions to visible counts even if handed a matching local identity", () => {
  const invoke = install(activity as extensions.PackageManifest);
  const [remote, setRemote] = createSignal(true);
  dispose = render(() => createComponent(PackageActivity, {
    sources: [activity.id], selection, get remote() { return remote(); },
    read: () => ({ prompts: 1, replies: 1, tools: 0, other: 0, truncated: false }),
  }), host);
  expect(host.textContent).toContain("Events counted in this window 2");
  expect(host.textContent).toContain("on the computer where it runs");
  expect(host.querySelector(".ipkg-job, .ipkg-retained")).toBeNull();
  setRemote(false);
  expect(section()).not.toBeNull();
  setRemote(true);
  expect(section()).toBeNull();
  expect(invoke).not.toHaveBeenCalled();
});
