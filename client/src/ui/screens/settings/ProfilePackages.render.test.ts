// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import sample from "../../../extensions/examples/fleet-review.json";
import { packages, type InstalledPackage, type PackageManifest, type PackageSnapshot } from "../../../extensions/packages";
import {
  PROFILE_PACKAGE_PERMISSIONS, packageReference, type ProfilePackage,
} from "../../../extensions/profilePackages";
import { ProfilePackages } from "./ProfilePackages";

const preview = { manifest: sample as PackageManifest, digest: "a".repeat(64) };
const installed: InstalledPackage = { ...preview, enabled: true, source: "local", previous: null };
const reference = packageReference(preview);
const host = document.createElement("div");
let dispose: () => void;

function mount(initial: readonly ProfilePackage[] = [reference], action?: (ref: ProfilePackage) => HTMLElement) {
  const [snapshot, setSnapshot] = createSignal<PackageSnapshot>();
  const [requirements, setRequirements] = createSignal(initial);
  vi.spyOn(packages, "snapshot").mockImplementation(snapshot);
  const write = vi.spyOn(packages, "change");
  const read = vi.spyOn(packages, "refresh");
  const inspect = vi.spyOn(packages, "preview");
  const before = packages.diagnostics();
  let revision = 0;
  document.body.append(host);
  dispose = render(() => createComponent(ProfilePackages, { get requirements() { return requirements(); }, action }), host);
  return {
    setRequirements, update(items?: InstalledPackage[]) {
      setSnapshot(items && { packages: items, revision: ++revision });
    },
    expectReadOnly() {
      expect(write).not.toHaveBeenCalled();
      expect(read).not.toHaveBeenCalled();
      expect(inspect).not.toHaveBeenCalled();
      expect(packages.diagnostics()).toEqual(before);
    },
  };
}

afterEach(() => {
  dispose?.();
  host.remove();
  vi.restoreAllMocks();
});

const state = () => host.querySelector(".pp-state")?.textContent;
const count = () => host.querySelector("[role=status]")?.textContent;
const localClaims = () => host.querySelector(".pp-claims > div:nth-child(2)")?.textContent;
const details = () => host.querySelector<HTMLDetailsElement>(".pp-details")!;

it("keeps a saved activation visible across exact and different-version profile reviews", () => {
  const { update, expectReadOnly } = mount();
  const paused = { ...installed, enabled: false,
    incompatible: { slot: "overview.metric/1", required: 2, supported: 0, wasEnabled: true } };
  update([paused]);
  expect(state()).toBe("Newer API required");
  expect(host.textContent).toContain("Paused here.");
  expect(details().textContent).not.toContain("Disabled");
  update([{ ...paused, manifest: { ...paused.manifest, version: "0.2.0" } }]);
  expect(state()).toBe("Newer version installed (0.2.0)");
  expect(host.textContent).toContain("Paused here.");
  expect(details().textContent).not.toContain("Disabled");
  update([{ ...paused, incompatible: { ...paused.incompatible, wasEnabled: false } }]);
  expect(host.textContent).not.toContain("Paused here.");
  expect(details().textContent).toContain("Disabled");
  expectReadOnly();
});

it("tracks the shared package list, distinguishes unavailable from missing and counts enabled exact matches only", () => {
  const { update, expectReadOnly } = mount();
  expect(host.textContent).toContain("Until matched locally, these requirements are unverified.");
  expect(host.textContent).toContain("Applying a profile grants no permissions and leaves packages unchanged.");
  expect(host.querySelector(".pp-head bdi")?.textContent).toBe(sample.id);
  expect(host.querySelector(".pp-version")?.textContent).toBe(sample.version);
  expect(state()).toBe("Package list unavailable");
  expect(count()).toBe("0 of 1 ready");
  update([]);
  expect(state()).toBe("Not installed");
  expect(host.querySelector(".pp-claims")?.textContent).toContain("Count sessions needing attention");
  expect(details().querySelector(".pp-digest")?.textContent).toBe("SHA-256 " + preview.digest);
  expect(details().textContent).not.toContain("Local package");
  details().open = true;
  update([{ ...installed, enabled: false }]);
  expect(state()).toBe("Exact match, disabled");
  expect(details().querySelector(".chip")?.textContent).toBe("Disabled");
  expect(count()).toBe("0 of 1 ready");
  expect(details().open).toBe(true);
  update([installed]);
  expect(state()).toBe("Exact match, enabled");
  expect(details().querySelector(".chip")?.textContent).toBe("Enabled");
  expect(count()).toBe("1 of 1 ready");
  expect(details().textContent).toContain("Local package");
  expect(localClaims()).toBeUndefined();
  expect(host.querySelector("button")).toBeNull();
  update();
  expect(state()).toBe("Package list unavailable");
  expect(details().textContent).not.toContain("Local package");
  expect(count()).toBe("0 of 1 ready");
  expectReadOnly();
});

it("shows exact fingerprints, visibly distinguishes installed permissions and only advertises an exact rollback", () => {
  const { update, expectReadOnly } = mount();
  const changed = { ...installed, digest: "b".repeat(64) };
  update([changed]);
  expect(state()).toBe("Different fingerprint");
  expect([...details().querySelectorAll(".pp-digest")].map(el => el.textContent)).toEqual([
    "SHA-256 " + preview.digest, "SHA-256 " + changed.digest,
  ]);
  const permissions = [sample.permissions[0], "activity.groups.render/1"];
  const divergent = { ...changed, manifest: { ...sample, permissions } as PackageManifest };
  update([divergent]);
  expect(state()).toBe("Different permissions");
  expect(host.querySelector(".pp-claims > div")?.textContent).toContain("Count sessions without current data");
  expect(localClaims()).toContain("Local package");
  expect(localClaims()).toContain("Show Activity groups");
  expect([...host.querySelectorAll(".pp-claims dd .pp-different")].map(el => el.textContent)).toEqual(["Show Activity groups"]);
  expect([...details().querySelectorAll("code.pp-different")].map(el => el.textContent)).toEqual([permissions[1]]);
  expect([...details().querySelectorAll("code:not(.pp-digest)")].map(el => el.textContent))
    .toEqual([...sample.permissions, ...permissions]);
  update([{ ...divergent, manifest: { ...divergent.manifest, version: "0.0.10" } }]);
  expect(state()).toBe("Older version installed (0.0.10)");
  expect(localClaims()).toContain("Show Activity groups");
  const newer = { ...divergent, manifest: { ...divergent.manifest, version: "0.11.0" } };
  update([{ ...newer, previous: { ...preview, digest: "c".repeat(64) } }]);
  expect(state()).toBe("Newer version installed (0.11.0)");
  expect(host.querySelector(".pp-rollback")).toBeNull();
  update([{ ...newer, previous: { ...preview, manifest: { ...preview.manifest, permissions } } }]);
  expect(host.querySelector(".pp-rollback")).toBeNull();
  update([{ ...newer, previous: preview }]);
  expect(host.querySelector(".pp-rollback")?.textContent).toContain("An exact match is available for rollback.");
  expect(count()).toBe("0 of 1 ready");
  update([]);
  expect(localClaims()).toBeUndefined();
  expect(host.querySelector(".pp-rollback")).toBeNull();
  expectReadOnly();
});

it("describes every schema permission in plain text and keeps raw tokens in the disclosure", () => {
  const requirements = PROFILE_PACKAGE_PERMISSIONS.map((permission, i) => ({
    ...reference, id: "studio.test" + i, permissions: [permission],
  }));
  const { update, expectReadOnly } = mount(requirements);
  update([]);
  expect([...host.querySelectorAll(".pp-claims dd")].map(dd => dd.textContent)).toEqual([
    "Count sessions needing attention", "Count active sessions", "Count all sessions",
    "Count sessions without current data", "Show background sessions", "Show plan progress",
    "Show subagent activity", "Show Activity breakdown", "Show Activity groups",
    "Show counts and percentages from the selected session’s loaded Activity",
    "Show progress for the selected team phase", "Show a local task board",
    "Show board tasks linked to this conversation",
  ]);
  expect([...host.querySelectorAll(".pp-details code:not(.pp-digest)")].map(c => c.textContent)).toEqual(PROFILE_PACKAGE_PERMISSIONS);
  expect(host.querySelectorAll("details[open]")).toHaveLength(0);
  expectReadOnly();
});

it("renders host actions outside the disclosure without resetting them when package status changes", () => {
  const second = { ...reference, id: "studio.other" };
  const action = vi.fn((item: ProfilePackage) => {
    const button = document.createElement("button");
    button.textContent = item.id;
    return button;
  });
  const { update, setRequirements, expectReadOnly } = mount([reference, second], action);
  const controls = () => [...host.querySelectorAll(".pp-row > button")];
  const [first, other] = controls();
  expect(first.previousElementSibling).toBe(details());
  expect(action).toHaveBeenNthCalledWith(1, reference);
  expect(action).toHaveBeenNthCalledWith(2, second);
  update([installed]);
  expect(count()).toBe("1 of 2 ready");
  expect(action).toHaveBeenCalledTimes(2);
  expect(controls()[0]).toBe(first);
  setRequirements([second]);
  expect(controls()[0]).toBe(other);
  expect(state()).toBe("Not installed");
  setRequirements([]);
  expect(host.querySelector(".profile-packages")).toBeNull();
  expectReadOnly();
});
