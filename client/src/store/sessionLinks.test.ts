import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { webcrypto } from "node:crypto";
import { parseVisit, resolveVisit, startSessionLinks } from "./sessionLinks";
import { linkedPosition, setLinkedPosition } from "./linkedPosition";

const fake = vi.hoisted(() => ({
  machines: { peer: { ok: true, machine_id: "22222222-2222-4333-8444-555555555555" } },
  rows: vi.fn(), open: vi.fn(), take: vi.fn(), wake: () => {}, toast: vi.fn(),
}));
vi.mock("./machines", () => ({ machineCards: fake.machines }));
vi.mock("./catalog", () => ({ visitCandidates: fake.rows }));
vi.mock("./desk", () => ({ openSession: fake.open }));
vi.mock("./notices", () => ({ toast: fake.toast }));
vi.mock("../bridge", () => ({ inTauri: () => true }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: fake.take }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async (_: string, fn: () => void) => { fake.wake = fn; return () => {}; } }));
const token = ["v1", "11111111-2222-4333-8444-555555555555", "427bef25a56bf7bcfc7a6fd051f512cb", 42, "acba25512100f80b"].join(".");
const row = { computer: "peer", catalogKey: "run:run", key: "key", conversationId: "conversation", runId: "run", name: "codex/p/renamed" };
let dispose: (() => void) | undefined;

beforeEach(() => {
  vi.clearAllMocks(); vi.stubGlobal("crypto", webcrypto);
  fake.rows.mockReturnValue([row]); fake.machines.peer.ok = true;
});
afterEach(() => { dispose?.(); setLinkedPosition(undefined); vi.unstubAllGlobals(); });

it("opens only the matched conversation on this machine, across labels and SSH aliases", async () => {
  const request = parseVisit(token)!;
  expect(await resolveVisit(request)).toMatchObject({row, seq: 42});
  expect(fake.rows).toHaveBeenCalledWith("peer","11111111-2222-4333-8444-555555555555");
  fake.rows.mockReturnValue([{...row,runId:"resumed"}]);
  expect(await resolveVisit(request)).toMatchObject({seq:undefined});
  fake.rows.mockReturnValue([{...row,conversationId:"cleared"}]);
  expect(await resolveVisit(request)).toBeUndefined();
  fake.rows.mockReturnValue([row,row]);
  expect(await resolveVisit(request)).toBeUndefined();
  fake.rows.mockReturnValue([row]);
  fake.machines.peer.ok = false;
  expect(await resolveVisit(request)).toBeUndefined();
});
it("handles an early OS activation and a repeated click after the catalog warms up", async () => {
  fake.take.mockResolvedValueOnce(token).mockResolvedValueOnce(token.split(".").slice(0,3).join("."));
  fake.rows.mockReturnValueOnce([]);
  dispose = startSessionLinks();
  await vi.waitFor(() => expect(linkedPosition()?.seq).toBe(42));
  expect(fake.open).toHaveBeenCalledTimes(1);
  expect(fake.open).toHaveBeenCalledWith(expect.objectContaining({computer:"peer", key:"run:run",attention:true}));
  fake.wake();
  await vi.waitFor(() => expect(fake.open).toHaveBeenCalledTimes(2));
  expect(linkedPosition()).toBeUndefined();
});
it("rejects extra directives and out-of-range positions", () => {
  for (const bad of [token+"?run=x", token+"\n",token.replace(".42.",".0."),token.replace(".42.",".9007199254740992.")]) {
    expect(parseVisit(bad)).toBeUndefined();
  }
});
