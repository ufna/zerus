// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { changeSnapshot, parseSnapshot, snapshotBusy, snapshotText } from "../../extensions/activitySnapshot";
import { restoreSettings, setSetting, settingsReady } from "../../store/settings";
import { PackageActivity, SavedActivitySnapshot } from "./PackageActivity";

const sample = { prompts: 1, replies: 2, tools: 7, other: 3, truncated: true };
const key = "client/activitySnapshot";
const host = document.createElement("div");
let cleanup: (() => void)[] = [];

beforeEach(async () => {
  await settingsReady;
  document.body.append(host);
});
afterEach(async () => {
  cleanup.forEach(dispose => dispose());
  cleanup = [];
  host.replaceChildren();
  host.remove();
  restoreSettings();
  await setSetting(key, "");
});

function button(label: string) {
  const match = [...host.querySelectorAll("button")].find(el => el.textContent === label);
  if (!match) throw new Error("Missing action " + label);
  return match;
}

function card() {
  const [values, update] = createSignal(sample);
  const [sources, enable] = createSignal<string[]>([]);
  const read = vi.fn(values);
  cleanup.push(render(() => createComponent(PackageActivity, { get sources() { return sources(); }, read }), host));
  expect(read).not.toHaveBeenCalled();
  enable(["studio.activity"]);
  return { update, enable };
}

it("saves only on request, never stores identities, and compares across windows", async () => {
  const { update, enable } = card();
  expect(host.textContent).toContain("Last 256 entries only");
  expect(snapshotText()).toBe("");
  button("Save snapshot").click();
  await vi.waitFor(() => expect(snapshotBusy()).toBe(false));
  const saved = snapshotText();
  expect(JSON.parse(saved)).toEqual({ version: 1, at: expect.any(Number), ...sample });
  update({ ...sample, tools: 12, truncated: false });
  expect(snapshotText()).toBe(saved);
  expect([...host.querySelectorAll("dd")].map(el => el.textContent)).toEqual(["1", "2", "12", "3", "1", "2", "7", "3"]);
  expect(host.querySelectorAll(".warn")).toHaveLength(1);
  button("Replace snapshot…").click();
  button("Cancel").click();
  expect(snapshotText()).toBe(saved);
  button("Replace snapshot…").click();
  button("Replace").click();
  await vi.waitFor(() => expect(snapshotBusy()).toBe(false));
  expect(parseSnapshot(snapshotText())?.tools).toBe(12);
  enable([]);
  expect(host.querySelector(".icard")).toBeNull();
  cleanup.push(render(() => createComponent(SavedActivitySnapshot, {}), host));
  expect(host.textContent).toContain("Saved Activity snapshot");
  button("Delete snapshot…").click();
  button("Cancel").click();
  expect(parseSnapshot(snapshotText())?.tools).toBe(12);
  button("Delete snapshot…").click();
  button("Delete").click();
  await vi.waitFor(() => expect(snapshotBusy()).toBe(false));
  expect(snapshotText()).toBe("");
  expect(host.querySelector(".ipkg-snapshot")).toBeNull();
});

it("requires a fresh review after the selection or comparison changes", async () => {
  const { update } = card();
  expect(await changeSnapshot("", sample)).toBe(true);
  const before = snapshotText();
  button("Replace snapshot…").click();
  update({ ...sample, replies: 4 });
  expect(host.textContent).not.toContain("Replace the saved counts");
  button("Replace snapshot…").click();
  await setSetting(key, JSON.stringify({ ...JSON.parse(before), at: 123 }));
  expect(host.textContent).not.toContain("Replace the saved counts");
  expect(await changeSnapshot(before, null)).toBe(false);
  expect(parseSnapshot(snapshotText())?.at).toBe(123);
});

it("rejects malformed, oversized and out-of-scope snapshots, preserving an explicit way to clear them", async () => {
  for (const edit of [{ version: 2 }, { at: -1 }, { at: 9e15 }, { prompts: -1 }, { other: 1.2 }, { tools: 256 },
    { tools: "7" }, { truncated: 1 }, { prompts: 0, replies: 0, tools: 0, other: 0 }, { name: "private" }]) {
    expect(parseSnapshot(JSON.stringify({ version: 1, at: 123, ...sample, ...edit }))).toBeUndefined();
  }
  expect(parseSnapshot(" ".repeat(257) + JSON.stringify({ version: 1, at: 123, ...sample }))).toBeUndefined();
  expect(await changeSnapshot("", { ...sample, tools: Infinity })).toBe(false);
  expect(snapshotText()).toBe("");
  const input = { ...sample, id: "private" };
  expect(await changeSnapshot("", input)).toBe(true);
  expect(snapshotText()).not.toContain("private");
  await setSetting(key, "{bad");
  cleanup.push(render(() => createComponent(SavedActivitySnapshot, {}), host));
  expect(host.textContent).toContain("Saved snapshot unavailable");
  expect(host.textContent).not.toContain("{bad");
  button("Delete snapshot…").click();
  button("Delete").click();
  await vi.waitFor(() => expect(snapshotBusy()).toBe(false));
  expect(snapshotText()).toBe("");
});
