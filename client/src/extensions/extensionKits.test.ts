// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { restoreSettings, setSetting, settingsReady } from "../store/settings";
import sample from "./examples/profiles/studio-kit.json";
import studio from "./examples/profiles/studio.json";
import focus from "./examples/profiles/focus.json";
import messageMix from "./examples/message-mix-widget.json";
import { canExportKit, exportKitFile, KitPackageError, MAX_KIT_BYTES, readExtensionKit } from "./extensionKits";
import { MAX_PACKAGE_BYTES, packages, type InstalledPackage, type PackagePreview } from "./packages";
import { packageReference } from "./profilePackages";
import { encodeProfiles, MAX_PACKAGE_PROFILE_BYTES, parseProfile } from "./profiles";

const profile = parseProfile(JSON.stringify(studio))!;
const rawProfile = JSON.stringify(studio);
const manifestTexts = sample.packages.map(m => JSON.stringify(m));
const wrap = (manifests = manifestTexts, p = rawProfile) =>
  '{"packages":[' + manifests.join(",\n") + '],"kind":"zerus.extension-kit","profile":' + p + ',"schema":1}';
const bytes = (s: string) => new TextEncoder().encode(s).length;
const padded = (s: string, n: number) => "{".padEnd(n - bytes(s) + 1) + s.slice(1);

// The shared manifests are in native canonical field order. Native validation
// runs in production, including the independent compatibility and grant checks.
function preview(text: string): PackagePreview {
  const manifest = JSON.parse(text);
  return { manifest, digest: createHash("sha256").update(JSON.stringify(manifest)).digest("hex") };
}
const installed: InstalledPackage[] = manifestTexts.map((s, i) => ({
  ...preview(s), source: "local", enabled: i === 1, previous: null,
}));
const snapshot = { revision: 23, packages: [...installed].reverse() };
const save = () => setSetting("client/extensionProfilesWithPackages", encodeProfiles([profile], 2)!, { persist: false });

beforeEach(async () => { await settingsReady; });
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  restoreSettings();
});

it("validates the shared kit without reading installed packages or mutating state", async () => {
  const invoke = vi.fn(async (name: string, args: { text: string }) => {
    expect(name).toBe("extension_package_preview");
    return preview(args.text);
  });
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const read = vi.spyOn(packages, "snapshot");
  const kit = await readExtensionKit(JSON.stringify(sample, null, 2));
  expect(kit.profile).toEqual(studio);
  expect([...kit.items.keys()]).toEqual(studio.packages.map(pin => pin.id));
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(read).not.toHaveBeenCalled();
});

it("preserves a widget through kit import and rejects deeper row arrays before native preview", async () => {
  const raw = JSON.stringify(messageMix);
  const item = preview(raw);
  const saved = JSON.stringify({ ...studio, packages: [packageReference(item)] });
  const validate = vi.spyOn(packages, "preview").mockResolvedValue(item);
  const kit = await readExtensionKit(wrap([raw], saved));
  expect(kit.items.get(messageMix.id)).toEqual({ text: raw, item });
  expect(validate).toHaveBeenCalledExactlyOnceWith(raw);
  validate.mockClear();
  await expect(readExtensionKit(wrap([raw.replace('"count":[', '"count":[[],')], saved))).rejects.toThrow();
  expect(validate).not.toHaveBeenCalled();
});

it("preserves each raw object, quoted delimiters and escaped keys, with one preview in flight", async () => {
  const first = JSON.stringify(sample.packages[0], null, 2).replace('"id":', '"\\u0069d":');
  const second = manifestTexts[1];
  const text = wrap([first, second], JSON.stringify({ ...studio, name: 'Фокус "}, { [\\"id": ]' }));
  let release!: () => void;
  const waiting = new Promise<void>(resolve => { release = resolve; });
  const validate = vi.spyOn(packages, "preview").mockImplementation(async raw => preview(raw))
    .mockImplementationOnce(async raw => { await waiting; return preview(raw); });
  const reading = readExtensionKit(text);
  expect(validate.mock.calls).toEqual([[first]]);
  release();
  const kit = await reading;
  expect(validate.mock.calls).toEqual([[first], [second]]);
  expect([...kit.items.values()]).toEqual([first, second].map(raw => ({ text: raw, item: preview(raw) })));
});

it("rejects malformed or ambiguous envelopes, duplicate decoded keys and excessive nesting before preview", async () => {
  const validate = vi.spyOn(packages, "preview");
  const text = wrap();
  for (const bad of [
    "", "null", "[]", text + "{}", text.replace(',"kind"', '"kind"'), JSON.stringify({ ...sample, extra: true }),
    text.replace('"schema":1}', '"schema":2}'), text.replace("zerus.extension-kit", "zerus.other"),
    text.replace('"kind":', '"k\\u0069nd":"other","kind":'), text.replace('"profile":', '"profile":{},"profile":'),
    text.replace('"name":', '"na\\u006de":"spoof","name":'), text.replace('"id":', '"\\u0069d":"a.b","id":'),
    text.replace('"display":', '"display":"counts","display":'), text.replace('"kinds":[', '"kinds":[[]],"kinds":['),
    text.replace('"kinds":[', '"kinds":[[[[]]],'), "[".repeat(10000) + "]".repeat(10000),
    wrap([], rawProfile), wrap([manifestTexts[0]]), wrap([...manifestTexts, manifestTexts[0]]),
    wrap(["null", manifestTexts[1]]), wrap(manifestTexts, JSON.stringify(focus)),
    wrap(manifestTexts, JSON.stringify({ ...studio, packages: [studio.packages[0], studio.packages[0]] })),
  ]) await expect(readExtensionKit(bad)).rejects.toThrow();
  expect(validate).not.toHaveBeenCalled();
});

it("keeps a native minimum version error scoped to the expected kit pin", async () => {
  const mismatch = { slot: "session.inspector/1", required: 3, supported: 2 };
  const validate = vi.spyOn(packages, "preview").mockRejectedValueOnce(mismatch)
    .mockRejectedValueOnce({ ...mismatch, unknown: true });
  await expect(readExtensionKit(wrap())).rejects.toMatchObject({ id: studio.packages[0].id, mismatch });
  await expect(readExtensionKit(wrap())).rejects.toMatchObject({ id: studio.packages[0].id, mismatch: undefined });
  expect(validate).toHaveBeenCalledTimes(2);
});

it("rejects duplicate or reordered payloads and attributes mismatches only to the expected validated pin", async () => {
  const validate = vi.spyOn(packages, "preview").mockImplementation(async raw => preview(raw));
  const [first, second] = studio.packages;
  for (const [manifests, expected] of [
    [[...manifestTexts].reverse(), first.id], [[manifestTexts[0], manifestTexts[0]], second.id],
    [[manifestTexts[0].replace(first.id, "untrusted.id"), manifestTexts[1]], first.id],
  ] as const) {
    await expect(readExtensionKit(wrap([...manifests]))).rejects.toMatchObject({ id: expected });
  }
  expect(validate).not.toHaveBeenCalled();
  for (const patch of [
    { digest: "b".repeat(64) }, { version: "0.2.0" }, { permissions: [...second.permissions].reverse() },
  ]) {
    const data = wrap(manifestTexts, JSON.stringify({ ...studio, packages: [first, { ...second, ...patch }] }));
    await expect(readExtensionKit(data)).rejects.toMatchObject({ id: second.id });
  }
  validate.mockClear().mockRejectedValueOnce("permissions");
  await expect(readExtensionKit(wrap())).rejects.toBeInstanceOf(KitPackageError);
  expect(validate).toHaveBeenCalledOnce();
});

it("preserves unknown manifest fields for strict native rejection and hides untrusted diagnostic text", async () => {
  const unknown = manifestTexts[0].replace('"requires":{', '"requires":{"unexpected":"untrusted",');
  const invoke = vi.fn().mockRejectedValue(new Error("untrusted"));
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  await expect(readExtensionKit(wrap([unknown, manifestTexts[1]]))).rejects.toMatchObject({
    id: studio.packages[0].id, message: expect.not.stringContaining("untrusted"),
  });
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0][1]).toEqual({ text: unknown });
  await expect(readExtensionKit("untrusted")).rejects.toThrow("Invalid extension kit");
});

it("enforces raw UTF-8 limits on every object before native work and honors the 1 MiB kit budget", async () => {
  const validate = vi.spyOn(packages, "preview").mockImplementation(async raw => preview(raw));
  const p = padded(JSON.stringify({ ...studio, name: "Студия" }), MAX_PACKAGE_PROFILE_BYTES);
  const full = manifestTexts.map(raw => padded(raw, MAX_PACKAGE_BYTES));
  await expect(readExtensionKit(wrap(full, p))).resolves.toBeDefined();
  validate.mockClear();
  await expect(readExtensionKit(wrap(full, "{ " + p.slice(1)))).rejects.toThrow();
  await expect(readExtensionKit(wrap([full[0], "{ " + full[1].slice(1)]))).rejects.toMatchObject({ id: studio.packages[1].id });
  expect(validate).not.toHaveBeenCalled();

  const many = Array.from({ length: 16 }, (_, i) =>
    padded(manifestTexts[0].replace("studio.groups", "studio.groups-" + i), 60 * 1024));
  const refs = many.map(raw => packageReference(preview(raw)));
  const content = wrap(many, JSON.stringify({ ...studio, name: "Код", packages: refs }));
  const atLimit = content + " ".repeat(MAX_KIT_BYTES - bytes(content));
  expect(bytes(atLimit)).toBe(1024 * 1024);
  await expect(readExtensionKit(atLimit + " ")).rejects.toThrow();
  expect(validate).not.toHaveBeenCalled();
  expect((await readExtensionKit(atLimit)).items.size).toBe(16);
  expect(validate).toHaveBeenCalledTimes(16);
});

it("requires every current copy for export and sends only the saved profile and snapshot revision to the picker", async () => {
  const invoke = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const state = vi.spyOn(packages, "snapshot").mockReturnValue(undefined);
  const busy = vi.spyOn(packages, "saving").mockReturnValue(false);
  expect(canExportKit(profile)).toBe(false);
  state.mockReturnValue({ revision: 1, packages: [installed[0]] });
  expect(canExportKit(profile)).toBe(false);
  state.mockReturnValue({ revision: 2, packages: [{ ...installed[0], digest: "a".repeat(64), previous: installed[0] }, installed[1]] });
  expect(canExportKit(profile)).toBe(false);
  state.mockReturnValue(snapshot);
  expect(canExportKit(parseProfile(JSON.stringify(focus))!)).toBe(false);
  expect(canExportKit(profile)).toBe(true);
  await expect(exportKitFile(profile)).rejects.toThrow();
  await save();
  state.mockReturnValue({ revision: 1, packages: [{ ...installed[0], publisherKey: "a".repeat(64) }, installed[1]] });
  expect(canExportKit(profile)).toBe(false);
  await expect(exportKitFile(profile)).rejects.toThrow();
  state.mockReturnValue(snapshot);
  busy.mockReturnValue(true);
  expect(canExportKit(profile)).toBe(false);
  await expect(exportKitFile(profile)).rejects.toThrow();
  busy.mockReturnValue(false);
  await expect(exportKitFile({ ...profile, name: "Other" })).rejects.toThrow();
  expect(invoke).not.toHaveBeenCalled();
  expect(await exportKitFile(profile)).toBe(false);
  expect(await exportKitFile(profile)).toBe(true);
  expect(invoke.mock.calls.map(args => args.slice(0, 2))).toEqual(Array(2).fill([
    "save_extension_kit_file", { profile: JSON.stringify(profile), revision: 23 },
  ]));
  invoke.mockRejectedValueOnce(new Error("stale"));
  await expect(exportKitFile(profile)).rejects.toThrow("stale");
});

it("downloads only matching current manifests in profile order and revokes the browser URL", async () => {
  await save();
  const unrelated = { ...installed[0], manifest: { ...installed[0].manifest, id: "another.id" } };
  vi.spyOn(packages, "snapshot").mockReturnValue({ revision: 1, packages: [
    unrelated, { ...installed[1], previous: unrelated }, installed[0],
  ] });
  vi.useFakeTimers();
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:kit");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    expect(this.href).toBe("blob:kit");
    expect(this.download).toBe("zerus-extension-kit.json");
  });
  expect(await exportKitFile(profile)).toBe(true);
  expect(click).toHaveBeenCalledOnce();
  const file = create.mock.calls[0][0] as Blob;
  vi.runOnlyPendingTimers();
  expect(revoke).toHaveBeenCalledWith("blob:kit");
  expect(JSON.parse(await file.text())).toEqual(sample);
});

it("refuses a kit export for a paused pin without opening the picker or exporting host-specific status", async () => {
  await save();
  const invoke = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const reason = { slot: "session.inspector/1", required: 2, supported: 1 };
  const state = vi.spyOn(packages, "snapshot");
  for (const wasEnabled of [true, false]) {
    const incompatible = { ...installed[0], enabled: false, incompatible: { ...reason, wasEnabled } };
    state.mockReturnValue({ revision: 1, packages: [incompatible, installed[1]] });
    expect(canExportKit(profile)).toBe(false);
    await expect(exportKitFile(profile)).rejects.toThrow();
  }
  state.mockReturnValue({ revision: 2, packages: [
    { ...installed[0], previous: { ...installed[0], digest: "1".repeat(64) }, rollbackIncompatible: reason }, installed[1],
  ] });
  expect(canExportKit(profile)).toBe(true);
  expect(invoke).not.toHaveBeenCalled();
});
