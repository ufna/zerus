// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { afterEach, expect, it, vi } from "vitest";
import groups from "./examples/activity-groups.json";
import background from "./examples/background.json";
import messageMix from "./examples/message-mix-widget.json";
import exampleText from "./examples/catalogs/kiln.json?raw";
import {
  catalogBlockReason, forgetRepository, MAX_CATALOG_BYTES, previewRecovery, readCatalogFile, readRepositoryCatalog,
  readReleaseCatalog, recoverRepository, rememberRepository, repositoryDetails, repositoryStatus, withdrawalMatches, withdrawalState,
} from "./catalogFile";
import { extensionCatalog } from "./extensionCatalog";
import type { PackageManifest, PackagePreview, PackageSnapshot } from "./packages";
import { packageReference } from "./profilePackages";

function preview(id: string, version: string, sample = groups as PackageManifest): PackagePreview {
  const manifest = { ...sample, id, version };
  return { manifest, digest: createHash("sha256").update(JSON.stringify(manifest)).digest("hex") };
}
function pin({ manifest, digest }: PackagePreview) {
  return { id: manifest.id, version: manifest.version, digest };
}
const item = preview("orbit.events", "2.0.0");
const mixed = preview("orbit.work", "0.1.0", background as PackageManifest);
const previous = preview("orbit.events", "1.0.0");
const withdrawn = [pin(previous), pin(preview("orbit.events", "0.9.0"))];
const catalog = {
  schema: 1, kind: "zerus-extension-catalog", namespace: "orbit", packages: [item, mixed], withdrawn,
};
const publicKey = "ab12".repeat(16);
const signed = JSON.stringify({ schema: 1, kind: "zerus-signed-catalog", catalog, signature: "c".repeat(128) }, null, 2);
const nextKey = "cd34".repeat(16);
const source = "ef56".repeat(16);
const revision = "cd67".repeat(16);
const edition = { sequence: 10, issuedAt: 1_800_000_000, expiresAt: 1_800_086_400 };
const numbered = JSON.stringify({
  schema: 2, kind: "zerus-signed-catalog", catalog, ...edition, signature: "c".repeat(128),
}, null, 2);
const rotation = JSON.stringify({ ...JSON.parse(numbered), nextKey, nextSignature: "d".repeat(128) });

function setup() {
  const invoke = vi.fn().mockResolvedValue(catalog);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  return invoke;
}
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("requests only the native pinned release and leaves its unsigned listings unchanged", async () => {
  const invoke = setup();
  const commit = "ab".repeat(20), digest = createHash("sha256").update(exampleText).digest("hex");
  const example = JSON.parse(exampleText);
  invoke.mockResolvedValueOnce({ commit, digest, catalog: example });
  const file = await readReleaseCatalog();
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0][0]).toBe("extension_release_catalog_preview");
  expect(invoke.mock.calls[0][1] ?? {}).toEqual({});
  expect(file.release).toStrictEqual({ commit, digest });
  expect(file.packages[0].proof).toBeUndefined();
  expect(file.publisherKey).toBeUndefined();
  invoke.mockResolvedValueOnce(example);
  const local = await readCatalogFile(exampleText);
  expect(local.release).toBeUndefined();
  expect(file).toStrictEqual({ ...local, release: { commit, digest } });
  invoke.mockResolvedValueOnce({ ...example, release: { commit, digest } });
  await expect(readCatalogFile(exampleText)).rejects.toThrow("Invalid extension catalog");
});

it("refuses malformed release receipts and never retries or exposes a private network error", async () => {
  const invoke = setup();
  const valid = { commit: "ab".repeat(20), digest: "cd".repeat(32), catalog };
  for (const bad of [null, {}, catalog, { ...valid, source: "other" }, { ...valid, commit: "ab".repeat(19) },
    { ...valid, commit: valid.commit.toUpperCase() }, { ...valid, commit: 1 }, { ...valid, digest: valid.digest.slice(1) },
    { ...valid, digest: valid.digest.toUpperCase() }, { ...valid, catalog: { ...catalog, edition } },
    { ...valid, catalog: { ...catalog, packages: [{ ...item, proof: {} }] } },
    { ...valid, catalog: { ...catalog, example: true } }]) {
    invoke.mockClear().mockResolvedValueOnce(bad);
    await expect(readReleaseCatalog()).rejects.toThrow("Invalid extension catalog");
    expect(invoke).toHaveBeenCalledOnce();
  }
  invoke.mockClear().mockRejectedValueOnce("private network error");
  await expect(readReleaseCatalog()).rejects.toThrow("Invalid extension catalog");
  expect(invoke).toHaveBeenCalledOnce();
});

it("forwards the original file once, keeps native digests and returns manifest-only writer input", async () => {
  const invoke = setup();
  const raw = JSON.stringify(catalog, null, 2);
  expect(invoke).not.toHaveBeenCalled();
  const result = await readCatalogFile(raw);
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual(["extension_catalog_preview", { text: raw }]);
  expect(result).toEqual({
    namespace: "orbit", withdrawn,
    packages: [item, mixed].map(pkg => ({
      text: JSON.stringify(pkg.manifest), item: pkg, reference: packageReference(pkg),
    })),
  });
  for (const entry of result.packages) {
    expect(createHash("sha256").update(entry.text).digest("hex")).toBe(entry.reference.digest);
  }
  const withdrawalsOnly = { ...catalog, packages: [] };
  invoke.mockResolvedValueOnce(withdrawalsOnly);
  expect((await readCatalogFile(JSON.stringify(withdrawalsOnly))).packages).toEqual([]);
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("preserves the widget declaration and exposes only its exact grant for a file listing", async () => {
  const invoke = setup();
  const item = preview("orbit.mix", "1.0.0", messageMix as PackageManifest);
  const file = { ...catalog, packages: [item] };
  invoke.mockResolvedValueOnce(file);
  const result = await readCatalogFile(JSON.stringify(file));
  expect(result.packages).toEqual([{ text: JSON.stringify(item.manifest), item, reference: packageReference(item) }]);
  invoke.mockResolvedValueOnce({ ...file, packages: [
    { ...item, manifest: { ...item.manifest, permissions: [...item.manifest.permissions, "activity.groups.render/1"] } },
  ] });
  await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
});

it("keeps explicit slot floor bytes and digests only on available package manifests", async () => {
  const invoke = setup();
  const minimum = [{ slot: "session.inspector/1", minor: 2 }];
  const available = preview("orbit.events", "2.0.0", {
    ...item.manifest, requires: { ...item.manifest.requires, minimum },
  });
  const unavailable = [{ ...pin(mixed), slot: "sessions.view/1", required: 1, supported: 0 }];
  invoke.mockResolvedValueOnce({ ...catalog, packages: [available], unavailable, edition });
  const file = await readCatalogFile(numbered, publicKey);
  expect(file.packages).toHaveLength(1);
  expect(file.packages[0].proof).toStrictEqual({ text: numbered, publicKey });
  expect(file.packages[0].text).toBe(JSON.stringify(available.manifest));
  expect(createHash("sha256").update(file.packages[0].text).digest("hex")).toBe(available.digest);
  expect(file.unavailable).toStrictEqual(unavailable);
  expect(file.unavailable?.[0]).not.toHaveProperty("proof");
  expect(file.unavailable?.[0]).not.toHaveProperty("manifest");
  invoke.mockResolvedValueOnce({ ...catalog, packages: [], withdrawn: [], unavailable });
  expect(await readCatalogFile("{}")).toStrictEqual({ namespace: "orbit", packages: [], withdrawn: [], unavailable });
  invoke.mockResolvedValueOnce({ ...catalog, packages: [{ ...available, manifest: {
    ...available.manifest, requires: { ...available.manifest.requires, minimum: [] },
  } }] });
  await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
});

it("shares active listing limits and uniqueness checks across available and unavailable packages", async () => {
  const invoke = setup();
  const skipped = { ...pin(mixed), slot: "sessions.view/1", required: 65535, supported: 0 };
  const entries = Array.from({ length: 16 }, (_, i) => ({
    ...skipped, ...pin(preview("orbit.inert-" + i, "2.0.0")),
  }));
  const only = { ...catalog, packages: [], withdrawn: [], unavailable: entries };
  invoke.mockResolvedValueOnce(only);
  expect((await readCatalogFile("{}")).unavailable).toEqual(entries);
  const normal = { ...catalog, packages: [item], unavailable: [skipped] };
  for (const data of [
    { ...normal, unavailable: entries }, { ...normal, unavailable: [skipped, skipped] },
    { ...normal, unavailable: [{ ...skipped, id: item.manifest.id }] },
    { ...normal, unavailable: [{ ...skipped, digest: item.digest }] },
    { ...normal, withdrawn: [pin(mixed)] }, { ...normal, withdrawn: [{ ...pin(previous), digest: mixed.digest }] },
    ...[null, undefined, [], {}, [null], [{ ...skipped, text: "script" }], [{ ...skipped, proof: {} }],
      [{ ...skipped, id: "foreign.package" }], [{ ...skipped, version: "2.0" }], [{ ...skipped, digest: "a" }],
      ...["sessions.view/2", "host.unknown/1", "sessions.background/1", undefined].map(slot => [{ ...skipped, slot }]),
      ...[0, -1, 0.1, "1", 65536].map(required => [{ ...skipped, required }]),
      ...[-1, 1, 2, null, 0.1].map(supported => [{ ...skipped, required: 1, supported }]),
    ].map(unavailable => ({ ...normal, unavailable })),
  ]) {
    invoke.mockResolvedValueOnce(data);
    await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
  }
});

it("uses the supplied key only for native verification, sharing the exact input for rechecks without changing pins", async () => {
  const invoke = setup();
  const verified = await readCatalogFile(signed, publicKey);
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual([
    "extension_signed_catalog_preview", { text: signed, publicKey },
  ]);
  expect(verified.publisherKey).toBe(publicKey);
  const proof = verified.packages[0].proof;
  expect(proof).toStrictEqual({ text: signed, publicKey });
  expect(verified.packages[1].proof).toBe(proof);
  expect(Object.isFrozen(proof)).toBe(true);
  expect(verified.withdrawn).toEqual(withdrawn.map(ref => ({ ...ref, publisherKey: publicKey })));
  const plain = await readCatalogFile(JSON.stringify(catalog));
  expect(plain).not.toHaveProperty("publisherKey");
  expect(plain.withdrawn[0]).not.toHaveProperty("publisherKey");
  for (const [i, listing] of plain.packages.entries()) {
    expect(listing).not.toHaveProperty("proof");
    expect(verified.packages[i]).toStrictEqual({ ...listing, proof });
  }
});

it("rejects malformed or empty supplied keys and excessive signed files before IPC, never falling back to plain mode", async () => {
  const invoke = setup();
  for (const key of ["", " ", publicKey + " ", publicKey.slice(1), publicKey.toUpperCase(), "z".repeat(64), null, 1]) {
    await expect(readCatalogFile(signed, key as string)).rejects.toThrow("Invalid extension catalog");
  }
  await expect(readCatalogFile("é".repeat(MAX_CATALOG_BYTES / 2 + 1), publicKey)).rejects.toThrow();
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockRejectedValueOnce(new Error("untrusted response text"));
  await expect(readCatalogFile(signed, publicKey)).rejects.toThrow("Invalid extension catalog");
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0][0]).toBe("extension_signed_catalog_preview");
  await readCatalogFile(signed.padEnd(MAX_CATALOG_BYTES), publicKey);
  expect(invoke.mock.calls[1][0]).toBe("extension_signed_catalog_preview");
});

it("never trusts publisher fields or proofs supplied by the catalog projection itself", async () => {
  const invoke = setup();
  for (const raw of [
    { ...catalog, publisherKey: publicKey },
    { ...catalog, repository: true },
    { ...catalog, packages: [{ ...item, repository: true }] },
    { ...catalog, packages: [{ ...item, proof: { text: signed, publicKey } }] },
    { ...catalog, withdrawn: [{ ...withdrawn[0], publisherKey: publicKey }] },
    { ...catalog, packages: [{ ...item, manifest: { ...item.manifest, publisherKey: publicKey } }] },
  ]) {
    invoke.mockResolvedValueOnce(raw).mockResolvedValueOnce(raw);
    await expect(readCatalogFile(JSON.stringify(raw))).rejects.toThrow("Invalid extension catalog");
    await expect(readCatalogFile(signed, publicKey)).rejects.toThrow("Invalid extension catalog");
  }
});

it("shares one verified edition without adding metadata to proof, pins or package text", async () => {
  const invoke = setup();
  invoke.mockResolvedValueOnce({ ...catalog, edition });
  const result = await readCatalogFile(numbered, publicKey);
  expect(result.edition).toStrictEqual(edition);
  expect(Object.isFrozen(result.edition)).toBe(true);
  for (const [i, listing] of result.packages.entries()) {
    expect(listing.edition).toBe(result.edition);
    expect(listing.proof).toStrictEqual({ text: numbered, publicKey });
    expect(listing.reference).toStrictEqual(packageReference(catalog.packages[i]));
    expect(JSON.parse(listing.text)).toStrictEqual(catalog.packages[i].manifest);
  }
  for (const ref of result.withdrawn) expect(ref.edition).toBe(result.edition);
  const legacy = await readCatalogFile(signed, publicKey);
  for (const view of [legacy, ...legacy.packages, ...legacy.withdrawn]) expect(view).not.toHaveProperty("edition");
  invoke.mockRejectedValueOnce("expired");
  await expect(readCatalogFile(numbered, publicKey)).rejects.toBe("expired");
  expect(invoke).toHaveBeenCalledTimes(3);
});

it("bounds edition numbers, validity windows and handovers and rejects any unsigned metadata", async () => {
  const invoke = setup();
  const max = 253_402_300_799, span = 30 * 86400;
  for (const valid of [
    { sequence: 1, issuedAt: 1, expiresAt: 2 },
    { sequence: 0xffffffff, issuedAt: max - span, expiresAt: max, nextKey },
  ]) {
    invoke.mockResolvedValueOnce({ ...catalog, edition: valid });
    expect((await readCatalogFile(numbered, publicKey)).edition).toStrictEqual(valid);
  }
  for (const patch of [
    { edition }, { edition: undefined }, { nextKey }, { publisherSequence: 10 },
    { packages: [{ ...item, edition }] }, { withdrawn: [{ ...withdrawn[0], edition }] },
  ]) {
    invoke.mockResolvedValueOnce({ ...catalog, ...patch });
    await expect(readCatalogFile(JSON.stringify(catalog))).rejects.toThrow("Invalid extension catalog");
  }
  for (const bad of [null, undefined, {}, [], ...[
    ...[0, -1, 1.5, 0x100000000, "10"].map(sequence => ({ sequence })),
    ...[0, 1.5, "1", edition.expiresAt].map(issuedAt => ({ issuedAt })),
    ...[0, 1.5, "1", edition.issuedAt + span + 1].map(expiresAt => ({ expiresAt })),
    { issuedAt: max, expiresAt: max + 1 }, { extra: 1 },
    ...[undefined, null, "", publicKey, nextKey.toUpperCase(), "a".repeat(63)].map(nextKey => ({ nextKey })),
  ].map(patch => ({ ...edition, ...patch }))]) {
    invoke.mockResolvedValueOnce({ ...catalog, edition: bad });
    await expect(readCatalogFile(numbered, publicKey)).rejects.toThrow("Invalid extension catalog");
  }
});

it("requires a matching publisher and a newer edition for updates and disallows first installs from handovers", async () => {
  const invoke = setup();
  const legacy = (await readCatalogFile(signed, publicKey)).packages[0];
  const plain = (await readCatalogFile(JSON.stringify(catalog))).packages[0];
  invoke.mockResolvedValueOnce({ ...catalog, edition }).mockResolvedValueOnce({ ...catalog, edition: { ...edition, nextKey } });
  const offer = (await readCatalogFile(numbered, publicKey)).packages[0];
  const handover = (await readCatalogFile(rotation, publicKey)).packages[0];
  const local = { ...previous, enabled: true, source: "local" as const, previous: null };
  const pinned = { ...local, publisherKey: publicKey };
  const floor = { ...pinned, publisherSequence: edition.sequence };
  const bundled = extensionCatalog.find(entry => entry.kind === "package")!;
  expect(catalogBlockReason(bundled, pinned)).toBe("unsigned-offer");
  expect(catalogBlockReason(plain, pinned)).toBe("unsigned-offer");
  expect(catalogBlockReason(plain, local)).toBeUndefined();
  expect(catalogBlockReason(legacy, local)).toBe("unsigned-local");
  expect(catalogBlockReason(legacy, pinned)).toBeUndefined();
  expect(catalogBlockReason(legacy, floor)).toBe("sequence");
  expect(catalogBlockReason(offer)).toBeUndefined();
  expect(catalogBlockReason(handover)).toBe("handover");
  expect(catalogBlockReason(offer, local)).toBe("unsigned-local");
  expect(catalogBlockReason(handover, local)).toBe("handover");
  const exact = { ...floor, ...item, enabled: false };
  expect(catalogBlockReason(offer, exact)).toBeUndefined();
  expect(catalogBlockReason(offer, { ...exact, digest: previous.digest })).toBe("sequence");
  expect(catalogBlockReason(handover, exact)).toBe("sequence");
  for (const entry of [offer, handover]) {
    expect(catalogBlockReason(entry, { ...pinned, publisherKey: nextKey })).toBe("key");
    expect(catalogBlockReason(entry, pinned)).toBeUndefined();
    expect(catalogBlockReason(entry, { ...pinned, publisherSequence: 9 })).toBeUndefined();
    expect(catalogBlockReason(entry, floor)).toBe("sequence");
    expect(catalogBlockReason(entry, { ...pinned, publisherSequence: 11 })).toBe("sequence");
  }
});

it("uses the current key and the installed minimum edition for withdrawal notices even after rollback", async () => {
  const invoke = setup();
  invoke.mockResolvedValueOnce({ ...catalog, edition: { ...edition, nextKey } });
  const ref = (await readCatalogFile(rotation, publicKey)).withdrawn[0];
  const installed = { ...item, previous, enabled: true, source: "local" as const, publisherKey: publicKey };
  for (const publisherSequence of [9, 10, 11]) {
    const active = { ...installed, publisherSequence };
    const rolled = { ...active, ...previous, previous: item };
    const applies = publisherSequence <= edition.sequence;
    expect(withdrawalState(ref, { revision: 1, packages: [active] })).toBe(applies ? "previous" : "absent");
    expect(withdrawalState(ref, { revision: 2, packages: [rolled] })).toBe(applies ? "current" : "absent");
    expect(withdrawalMatches(ref, previous, publicKey, publisherSequence)).toBe(applies);
    expect(withdrawalMatches(ref, previous, nextKey, publisherSequence)).toBe(false);
    expect(withdrawalMatches({ ...pin(previous), publisherKey: publicKey }, rolled)).toBe(false);
  }
});

it("bounds UTF-8 before IPC, lets native reject duplicate spellings and hides untrusted errors", async () => {
  const invoke = setup();
  expect(MAX_CATALOG_BYTES).toBe(256 << 10);
  const exact = JSON.stringify(catalog).padEnd(MAX_CATALOG_BYTES);
  for (const input of [exact + " ", "é".repeat(MAX_CATALOG_BYTES / 2) + "a"]) {
    await expect(readCatalogFile(input)).rejects.toThrow();
  }
  expect(invoke).not.toHaveBeenCalled();
  await readCatalogFile(exact);
  const duplicate = '{"namespace":"secret","\\u006eamespace":"orbit"}';
  invoke.mockRejectedValueOnce(new Error("secret"));
  await expect(readCatalogFile(duplicate)).rejects.toThrow("Invalid extension catalog");
  expect(invoke.mock.calls[1][1]).toEqual({ text: duplicate });
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("accepts the bounds including multiple withdrawals of one ID, and rejects larger responses", async () => {
  const invoke = setup();
  const namespace = "a".repeat(40);
  const packages = Array.from({ length: 17 }, (_, i) => preview(namespace + ".pkg" + i, "2.0.0"));
  const old = Array.from({ length: 33 }, (_, i) => pin(preview(namespace + ".pkg0", "1.0." + i)));
  const atLimit = { ...catalog, namespace, packages: packages.slice(0, 16), withdrawn: old.slice(0, 32) };
  invoke.mockResolvedValueOnce(atLimit);
  const file = await readCatalogFile("{}");
  expect(file.packages).toHaveLength(16);
  expect(file.withdrawn).toEqual(atLimit.withdrawn);
  for (const over of [{ ...atLimit, packages }, { ...atLimit, withdrawn: old }]) {
    invoke.mockResolvedValueOnce(over);
    await expect(readCatalogFile("{}")).rejects.toThrow();
  }
});

it("rejects foreign, reserved or ambiguous identities before offering a listing", async () => {
  const invoke = setup();
  const bad = async (data: unknown) => {
    invoke.mockResolvedValueOnce(data);
    await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
  };
  for (const data of [
    null, [], {}, { ...catalog, schema: 2 }, { ...catalog, kind: "zerus.extension-kit" },
    { ...catalog, url: "https://example.invalid" }, { ...catalog, withdrawn: null },
    { ...catalog, packages: "invalid" }, { ...catalog, packages: [], withdrawn: [] },
    { ...catalog, packages: [item, previous] }, { ...catalog, withdrawn: [pin(item)] },
    { ...catalog, withdrawn: [{ ...pin(item), digest: previous.digest }] },
    { ...catalog, withdrawn: [withdrawn[0], { ...withdrawn[0], digest: withdrawn[1].digest }] },
    { ...catalog, withdrawn: [{ ...withdrawn[0], digest: item.digest }] },
    { ...catalog, packages: [item, { ...mixed, digest: item.digest }] },
    { ...catalog, withdrawn: [withdrawn[0], { ...withdrawn[1], digest: previous.digest }] },
  ]) await bad(data);
  for (const namespace of ["", "studio", "zerus", "bad.name", "A", "1a", "a-", "a".repeat(41)]) {
    await bad({ ...catalog, namespace, packages: [preview(namespace + ".pkg", "0.1.0")], withdrawn: [] });
  }
  for (const fields of [
    ...["orb.events", "orbital.events", "orbit.", "orbit.A", "orbit..id", "orbit.a-", "orbit", null].map(id => ({ id })),
    ...["1.2", "1.02.3", "1.2.3-beta", "4294967296.0.0", "1.2.3 ", null].map(version => ({ version })),
  ]) {
    await bad({ ...catalog, packages: [{ ...item, manifest: { ...item.manifest, ...fields } }] });
    await bad({ ...catalog, withdrawn: [{ ...withdrawn[0], ...fields }] });
  }
  for (const digest of ["A".repeat(64), "z".repeat(64), "b".repeat(63), "a".repeat(65), 1]) {
    await bad({ ...catalog, packages: [{ ...item, digest }] });
    await bad({ ...catalog, withdrawn: [{ ...withdrawn[0], digest }] });
  }
});

it("does not forward free text, scripts or unexpected capabilities to the package writer", async () => {
  const invoke = setup();
  const manifest = item.manifest;
  const contribution = manifest.contributes[0];
  for (const data of [
    { ...catalog, withdrawn: [{ ...withdrawn[0], note: "custom" }] },
    { ...catalog, packages: [{ ...item, enabled: true }] },
    ...[
      { url: "https://example.invalid" }, { description: "custom" }, { script: "custom" },
      { requires: { ...manifest.requires, command: "custom" } }, { permissions: ["sessions.view.render/1"] },
      { requires: { extensions: 1, features: [...manifest.requires.features, "custom/1"] } },
      ...[
        { script: "custom" }, { id: "Free text" }, { query: "unknown/1" }, { scope: "all" },
        { rules: { ...groups.contributes[0].rules, url: "file:custom" } },
      ].map(patch => ({ contributes: [{ ...contribution, ...patch }] })),
    ].map(fields => ({ ...catalog, packages: [{ ...item, manifest: { ...manifest, ...fields } }] })),
  ]) {
    invoke.mockResolvedValueOnce(data);
    await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
  }
});

it("matches only exact installed or rollback pins regardless of enabled state, without IPC", () => {
  const invoke = setup();
  const snapshot: PackageSnapshot = {
    revision: 1, packages: [{ ...item, previous, enabled: false, source: "local" }],
  };
  expect(withdrawalState(pin(item), undefined)).toBe("unknown");
  expect(withdrawalState(pin(item), { revision: 0, packages: [] })).toBe("absent");
  expect(withdrawalState(pin(item), snapshot)).toBe("current");
  expect(withdrawalState(pin(previous), snapshot)).toBe("previous");
  expect(withdrawalState(withdrawn[1], snapshot)).toBe("absent");
  for (const ref of [pin(item), pin(previous)]) {
    for (const changed of [{ id: "orbit.other" }, { version: "2.0.1" }, { digest: mixed.digest }]) {
      expect(withdrawalState({ ...ref, ...changed }, snapshot)).toBe("absent");
    }
  }
  expect(invoke).not.toHaveBeenCalled();
});

it("requires the same publisher binding on withdrawals for both installed and rollback copies", async () => {
  setup();
  const verified = await readCatalogFile(signed, publicKey);
  const ref = verified.withdrawn[0];
  const unbound = { ...item, previous, enabled: true, source: "local" as const };
  const pinned = { ...unbound, publisherKey: publicKey };
  const current = { ...pinned, ...previous, previous: null };
  const snapshot = { revision: 1, packages: [pinned] };
  const live = { revision: 2, packages: [current] };
  expect(withdrawalMatches(ref, current)).toBe(true);
  expect(withdrawalMatches(ref, previous, pinned.publisherKey)).toBe(true);
  expect(withdrawalState(ref, live)).toBe("current");
  expect(withdrawalState(ref, snapshot)).toBe("previous");
  for (const other of [pin(previous), { ...ref, publisherKey: "0".repeat(64) }]) {
    expect(withdrawalMatches(other, current)).toBe(false);
    expect(withdrawalMatches(other, previous, pinned.publisherKey)).toBe(false);
    expect(withdrawalState(other, live)).toBe("absent");
    expect(withdrawalState(other, snapshot)).toBe("absent");
  }
  expect(withdrawalState(ref, { revision: 3, packages: [unbound] })).toBe("absent");
  expect(withdrawalState(pin(previous), { revision: 3, packages: [unbound] })).toBe("previous");
});

it("binds only the native repository result, after independently verifying the exact signed input", async () => {
  const invoke = setup();
  const raw = { text: numbered, publicKey, source, revision, saved: false };
  vi.spyOn(Date, "now").mockReturnValue(edition.issuedAt * 1000);
  invoke.mockResolvedValueOnce(raw).mockResolvedValue({ ...catalog, edition });
  const result = await readRepositoryCatalog();
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke.mock.calls[0][0]).toBe("extension_repository_preview");
  expect(invoke.mock.calls[0][1] ?? {}).toEqual({});
  expect(invoke.mock.calls[1].slice(0, 2)).toEqual(["extension_signed_catalog_preview", { text: numbered, publicKey }]);
  expect(result.repository).toBe(true);
  expect(result.edition).toEqual(edition);
  expect(result.packages[0].proof).toStrictEqual({ text: numbered, publicKey, repository: true, repositorySource: source, repositorySaved: false });
  expect(result.packages[1].proof).toBe(result.packages[0].proof);
  expect(Object.isFrozen(result.packages[0].proof)).toBe(true);
  const fromDisk = await readCatalogFile(numbered, publicKey);
  expect(fromDisk).not.toHaveProperty("repository");
  expect(result.withdrawn).toStrictEqual(fromDisk.withdrawn);
  expect(fromDisk.packages[0].proof).toStrictEqual({ text: numbered, publicKey });
  expect(result.packages[0].reference).toStrictEqual(fromDisk.packages[0].reference);
});

it("reads only the saved source and exact floor locally, rejecting malformed or ambiguous state", async () => {
  const invoke = setup();
  const saved = { source, lastAccepted: edition.sequence, revision };
  invoke.mockResolvedValueOnce(null).mockResolvedValueOnce(saved);
  expect(await repositoryStatus()).toBeNull();
  const result = await repositoryStatus();
  expect(result).toStrictEqual(saved);
  expect(Object.isFrozen(result)).toBe(true);
  for (const bad of [undefined, [], {}, { source }, { ...saved, source: source.toUpperCase() },
    { source, lastAccepted: edition.sequence }, { ...saved, revision: revision.toUpperCase() }, { ...saved, revision: null },
    { ...saved, source: source.slice(1) }, { ...saved, text: numbered },
    ...[0, -1, 0.1, "10", 2 ** 32].map(lastAccepted => ({ source, lastAccepted, revision })),
  ]) {
    invoke.mockResolvedValueOnce(bad);
    await expect(repositoryStatus()).rejects.toBe("storage");
  }
  expect(invoke.mock.calls.every(([cmd, args]) =>
    cmd === "extension_repository_status" && Object.keys(args ?? {}).length === 0)).toBe(true);
  invoke.mockClear();
  await expect(forgetRepository({ ...saved, lastAccepted: 0 })).rejects.toBe("storage");
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce(null);
  await forgetRepository(saved);
  expect(invoke.mock.calls[0].slice(0, 2)).toStrictEqual(["extension_repository_forget", saved]);
  invoke.mockResolvedValueOnce(saved);
  await expect(forgetRepository(saved)).rejects.toBe("storage");
  invoke.mockRejectedValueOnce("changed");
  await expect(forgetRepository(saved)).rejects.toBe("changed");
});

it("inspects saved and live sources independently and preserves expired receipts for display", async () => {
  const invoke = setup();
  const saved = { source, lastAccepted: edition.sequence, revision };
  const checked = { issuedAt: 1, verifiedAt: 1, expiresAt: 1 + 30 * 86400, digest: item.digest };
  const empty = { saved: null, port: null, matches: null, publisherKey: null, checked: null };
  const offline = { ...empty, saved, checked };
  const changed = { ...offline, port: 1024, matches: false };
  const current = { ...changed, port: 65535, matches: true, publisherKey: publicKey };
  for (const raw of [empty, { ...empty, port: 1024 }, { ...empty, saved }, offline, changed, current,
    { ...current, checked: null }, { ...current, checked: { ...checked, verifiedAt: checked.expiresAt - 1 } },
  ]) {
    invoke.mockResolvedValueOnce(raw);
    const result = await repositoryDetails();
    expect(result).toStrictEqual(raw);
    expect(Object.isFrozen(result)).toBe(true);
    if (result.saved) expect(Object.isFrozen(result.saved)).toBe(true);
    if (result.checked) expect(Object.isFrozen(result.checked)).toBe(true);
  }
  expect(invoke.mock.calls.every(([cmd, args]) =>
    cmd === "extension_repository_details" && Object.keys(args ?? {}).length === 0)).toBe(true);
});

it("rejects ambiguous repository details and never retries a failed local inspection", async () => {
  const invoke = setup();
  const saved = { source, lastAccepted: edition.sequence, revision };
  const checked = { issuedAt: 10, verifiedAt: 11, expiresAt: 20, digest: item.digest };
  const valid = { saved, port: 1024, matches: true, publisherKey: publicKey, checked };
  for (const bad of [
    null, [], {}, { saved, port: 1024, matches: true, publisherKey: publicKey }, { ...valid, url: "file:custom" },
    { ...valid, saved: { ...saved, revision: "" } }, { ...valid, saved: null, matches: null, publisherKey: null },
    { ...valid, saved: null, checked: null }, { ...valid, port: null }, { ...valid, matches: false },
    { ...valid, matches: null, publisherKey: null }, { ...valid, matches: "true" },
    { ...valid, publisherKey: null }, { ...valid, publisherKey: publicKey.toUpperCase() },
    ...[1023, 65536, 1024.5, "1024", undefined].map(port => ({ ...valid, port })),
    ...[
      { digest: "bad" }, { signature: "extra" }, { issuedAt: 0 }, { issuedAt: 9.5 },
      { verifiedAt: 9 }, { verifiedAt: 11.5 }, { verifiedAt: 20 }, { verifiedAt: "12" },
      { expiresAt: 11 + 30 * 86400 }, { expiresAt: 20.5 },
      { issuedAt: 253_402_300_798, verifiedAt: 253_402_300_799, expiresAt: 253_402_300_800 },
    ].map(fields => ({ ...valid, checked: { ...checked, ...fields } })),
  ]) {
    invoke.mockClear().mockResolvedValueOnce(bad);
    await expect(repositoryDetails()).rejects.toBe("storage");
    expect(invoke).toHaveBeenCalledOnce();
  }
  invoke.mockClear().mockRejectedValueOnce("busy").mockRejectedValueOnce("private local error");
  await expect(repositoryDetails()).rejects.toBe("busy");
  await expect(repositoryDetails()).rejects.toBe("unavailable");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("remembers only a reviewed test source and carries the saved binding into later package proofs", async () => {
  vi.spyOn(Date, "now").mockReturnValue(edition.issuedAt * 1000);
  const invoke = setup();
  const raw = { source, text: numbered, publicKey, revision, saved: false };
  const saved = { source, lastAccepted: edition.sequence, revision };
  invoke.mockResolvedValueOnce(raw).mockResolvedValueOnce({ ...catalog, edition }).mockResolvedValueOnce(saved);
  const file = await readRepositoryCatalog();
  expect(await rememberRepository(file)).toStrictEqual(saved);
  expect(invoke.mock.calls[2].slice(0, 2)).toStrictEqual(["extension_repository_remember", { source, text: numbered }]);
  for (const bad of [{ ...saved, lastAccepted: saved.lastAccepted + 1 }, { ...saved, source: nextKey }]) {
    invoke.mockResolvedValueOnce(bad);
    await expect(rememberRepository(file)).rejects.toBe("changed");
  }
  invoke.mockResolvedValueOnce({ ...raw, saved: true }).mockResolvedValue({ ...catalog, edition });
  const bound = await readRepositoryCatalog();
  expect(bound.repositoryRevision).toBe(revision);
  expect(bound.repositoryProof).toStrictEqual({
    text: numbered, publicKey, repository: true, repositorySource: source, repositorySaved: true,
  });
  expect(bound.packages.every(entry => entry.proof === bound.repositoryProof)).toBe(true);
  const pasted = await readCatalogFile(numbered, publicKey);
  invoke.mockClear();
  await expect(rememberRepository(pasted)).rejects.toBe("changed");
  await expect(rememberRepository(bound)).rejects.toBe("changed");
  expect(invoke).not.toHaveBeenCalled();
});

it("binds both recovery checks to the saved revision and the write to the reviewed catalog digest", async () => {
  const invoke = setup();
  const saved = { source, lastAccepted: 41, revision };
  const replacement = "ac".repeat(32);
  const digest = "bc".repeat(32);
  const verified = { source: replacement, lastAccepted: 42, digest, publicKey: nextKey };
  const accepted = { source: replacement, lastAccepted: 42, revision: "ae".repeat(32) };
  invoke.mockResolvedValueOnce(verified).mockResolvedValueOnce(accepted);
  const review = await previewRecovery(saved, replacement);
  expect(review).toStrictEqual(verified);
  expect(Object.isFrozen(review)).toBe(true);
  expect(await recoverRepository(saved, review)).toStrictEqual(accepted);
  expect(invoke.mock.calls.map(call => call.slice(0, 2))).toStrictEqual([
    ["extension_repository_recovery_preview", { ...saved, replacement }],
    ["extension_repository_recover", { ...saved, replacement, edition: 42, digest }],
  ]);
  for (const bad of [{ ...accepted, lastAccepted: 43 }, { ...accepted, source }]) {
    invoke.mockResolvedValueOnce(bad);
    await expect(recoverRepository(saved, review)).rejects.toBe("changed");
  }
  invoke.mockResolvedValueOnce({ ...accepted, revision: "" });
  await expect(recoverRepository(saved, review)).rejects.toBe("storage");
});

it("never guesses the replacement and rejects malformed, mismatched and replayed recovery offers", async () => {
  const invoke = setup();
  const saved = { source, lastAccepted: 41, revision };
  const replacement = "ac".repeat(32);
  const verified = { source: replacement, lastAccepted: 42, digest: "bc".repeat(32), publicKey: nextKey };
  for (const bad of ["", source, replacement.slice(1), replacement.toUpperCase(), replacement + " ", replacement + "0"]) {
    await expect(previewRecovery(saved, bad)).rejects.toBe("changed");
  }
  await expect(previewRecovery({ ...saved, revision: "" }, replacement)).rejects.toBe("storage");
  await expect(recoverRepository(saved, { ...verified, lastAccepted: 41 })).rejects.toBe("changed");
  await expect(recoverRepository(saved, { ...verified, digest: "invalid" })).rejects.toBe("publisher");
  expect(invoke).not.toHaveBeenCalled();
  for (const bad of [null, {}, { ...verified, revision }, { ...verified, publicKey: "bad" },
    { ...verified, digest: verified.digest.toUpperCase() }, { ...verified, lastAccepted: 42.5 },
    { ...verified, lastAccepted: 2 ** 32 }, { ...verified, lastAccepted: 0 },
  ]) {
    invoke.mockResolvedValueOnce(bad);
    await expect(previewRecovery(saved, replacement)).rejects.toBe("publisher");
  }
  for (const bad of [{ source }, { source: nextKey }, { lastAccepted: 40 }, { lastAccepted: 41 }]) {
    invoke.mockResolvedValueOnce({ ...verified, ...bad });
    await expect(previewRecovery(saved, replacement)).rejects.toBe("changed");
  }
  expect(invoke.mock.calls.every(([cmd]) => cmd === "extension_repository_recovery_preview")).toBe(true);
});

it("refuses malformed repository IPC and superseded results before any second command", async () => {
  const invoke = setup();
  const raw = { text: numbered, publicKey, source, revision, saved: false };
  for (const invalid of [
    null, {}, [], { text: numbered }, { text: numbered, publicKey }, { ...raw, saved: "false" },
    { text: numbered, publicKey, source, saved: false }, { ...raw, revision: revision.toUpperCase() },
    { ...raw, revision: 1 }, { ...raw, revision: revision.slice(1) },
    { ...raw, source: source.toUpperCase() }, { ...raw, source: source.slice(1) }, { ...raw, saved: null },
    { ...raw, publicKey: "" }, { ...raw, publicKey: publicKey.toUpperCase() },
    { ...raw, text: 10 }, { ...raw, text: "é".repeat(MAX_CATALOG_BYTES) }, { ...raw, text: "" },
    { ...raw, url: "https://example.invalid/" }, { ...raw, repository: true },
  ]) {
    invoke.mockClear().mockResolvedValueOnce(invalid);
    await expect(readRepositoryCatalog()).rejects.toBe("publisher");
    expect(invoke).toHaveBeenCalledOnce();
  }
  let valid = true;
  invoke.mockClear().mockResolvedValueOnce(raw);
  const result = readRepositoryCatalog(() => valid);
  valid = false;
  await expect(result).rejects.toBe("unavailable");
  expect(invoke).toHaveBeenCalledOnce();
});

it("requires a current orbit edition with no handover and never retries a refused repository", async () => {
  const invoke = setup();
  const now = vi.spyOn(Date, "now").mockReturnValue(edition.issuedAt * 1000);
  for (const response of [
    catalog,
    { ...catalog, edition: { ...edition, nextKey } },
    { ...catalog, edition, namespace: "nova", packages: [preview("nova.tool", "1.0.0")], withdrawn: [] },
  ]) {
    invoke.mockClear().mockResolvedValueOnce({ text: numbered, publicKey, source, revision, saved: false }).mockResolvedValueOnce(response);
    await expect(readRepositoryCatalog()).rejects.toBe("publisher");
    expect(invoke).toHaveBeenCalledTimes(2);
  }
  for (const instant of [edition.issuedAt * 1000 - 1, edition.expiresAt * 1000]) {
    now.mockReturnValue(instant);
    invoke.mockResolvedValueOnce({ text: numbered, publicKey, source, revision, saved: false }).mockResolvedValueOnce({ ...catalog, edition });
    await expect(readRepositoryCatalog()).rejects.toBe("expired");
  }
  for (const error of ["unavailable", "metadata", "publisher", "limits", "delegation", "download", "storage", "busy", "changed"]) {
    invoke.mockClear().mockRejectedValueOnce(error);
    await expect(readRepositoryCatalog()).rejects.toBe(error);
    expect(invoke).toHaveBeenCalledOnce();
  }
  invoke.mockRejectedValueOnce("private transport details");
  await expect(readRepositoryCatalog()).rejects.toBe("unavailable");
});
